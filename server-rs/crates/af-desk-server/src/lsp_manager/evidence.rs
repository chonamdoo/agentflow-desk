use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};

use af_redact::redact_sensitive_text_untruncated;
use http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::impact::bound_pre_edit_impact;
use super::install::LspLanguage;
use super::jsonrpc::{
    NormalizedDiagnostic, NormalizedLocation, NormalizedRange, NormalizedSymbol, ReadQueryKind,
    validate_readonly_method,
};
use super::path_guard::CanonicalWorktreeRoot;
use super::{LspError, LspReadRequest, LspReadResponse};

pub const LSP_EVIDENCE_SOURCE: &str = "afdesk_lsp_manager";
pub const LSP_FALLBACK_TOOLS: [&str; 3] = ["Read", "Grep", "Glob"];

pub const TOOL_DEFINITION: &str = "lsp_definition";
pub const TOOL_REFERENCES: &str = "lsp_references";
pub const TOOL_HOVER: &str = "lsp_hover";
pub const TOOL_DOCUMENT_SYMBOLS: &str = "lsp_document_symbols";
pub const TOOL_WORKSPACE_SYMBOLS: &str = "lsp_workspace_symbols";
pub const TOOL_DIAGNOSTICS: &str = "lsp_diagnostics";
pub const TOOL_TYPE_DEFINITION: &str = "lsp_type_definition";
pub const TOOL_IMPACT: &str = "lsp_impact";

const MAX_EVIDENCE_FILE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_HOVER_BYTES: usize = 2048;
const MAX_LANGUAGE_SCAN_ENTRIES: usize = 256;

const ALLOWLISTED_READ_TOOLS: [&str; 8] = [
    TOOL_DEFINITION,
    TOOL_REFERENCES,
    TOOL_HOVER,
    TOOL_DOCUMENT_SYMBOLS,
    TOOL_WORKSPACE_SYMBOLS,
    TOOL_DIAGNOSTICS,
    TOOL_TYPE_DEFINITION,
    TOOL_IMPACT,
];

const ALL_LSP_LANGUAGES: [LspLanguage; 4] = [
    LspLanguage::Rust,
    LspLanguage::TypeScript,
    LspLanguage::Kotlin,
    LspLanguage::Swift,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LspCapabilityOp {
    Definition,
    References,
    Hover,
    DocumentSymbols,
    WorkspaceSymbols,
    Diagnostics,
    TypeDefinition,
    Impact,
}

impl LspCapabilityOp {
    pub const fn tool_name(self) -> &'static str {
        match self {
            Self::Definition => TOOL_DEFINITION,
            Self::References => TOOL_REFERENCES,
            Self::Hover => TOOL_HOVER,
            Self::DocumentSymbols => TOOL_DOCUMENT_SYMBOLS,
            Self::WorkspaceSymbols => TOOL_WORKSPACE_SYMBOLS,
            Self::Diagnostics => TOOL_DIAGNOSTICS,
            Self::TypeDefinition => TOOL_TYPE_DEFINITION,
            Self::Impact => TOOL_IMPACT,
        }
    }

    pub const fn to_read_query_kind(self) -> ReadQueryKind {
        match self {
            Self::Definition => ReadQueryKind::Definition,
            Self::References => ReadQueryKind::References,
            Self::Hover => ReadQueryKind::Hover,
            Self::DocumentSymbols => ReadQueryKind::DocumentSymbols,
            Self::WorkspaceSymbols => ReadQueryKind::WorkspaceSymbols,
            Self::Diagnostics => ReadQueryKind::Diagnostics,
            Self::TypeDefinition => ReadQueryKind::TypeDefinition,
            Self::Impact => ReadQueryKind::Impact,
        }
    }

    pub const fn from_read_query_kind(kind: ReadQueryKind) -> Self {
        match kind {
            ReadQueryKind::Definition => Self::Definition,
            ReadQueryKind::References => Self::References,
            ReadQueryKind::Hover => Self::Hover,
            ReadQueryKind::DocumentSymbols => Self::DocumentSymbols,
            ReadQueryKind::WorkspaceSymbols => Self::WorkspaceSymbols,
            ReadQueryKind::Diagnostics => Self::Diagnostics,
            ReadQueryKind::TypeDefinition => Self::TypeDefinition,
            ReadQueryKind::Impact => Self::Impact,
        }
    }

    pub fn from_tool_name(name: &str) -> Option<Self> {
        match name.trim() {
            TOOL_DEFINITION => Some(Self::Definition),
            TOOL_REFERENCES => Some(Self::References),
            TOOL_HOVER => Some(Self::Hover),
            TOOL_DOCUMENT_SYMBOLS => Some(Self::DocumentSymbols),
            TOOL_WORKSPACE_SYMBOLS => Some(Self::WorkspaceSymbols),
            TOOL_DIAGNOSTICS => Some(Self::Diagnostics),
            TOOL_TYPE_DEFINITION => Some(Self::TypeDefinition),
            TOOL_IMPACT => Some(Self::Impact),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdvertisedLspCapabilities {
    pub definition: bool,
    pub references: bool,
    pub hover: bool,
    pub document_symbols: bool,
    pub workspace_symbols: bool,
    pub diagnostics: bool,
    #[serde(default)]
    pub type_definition: bool,
}

fn capability_flag_enabled(raw: Option<&Value>) -> bool {
    match raw {
        Some(Value::Bool(enabled)) => *enabled,
        Some(Value::Object(_)) => true,
        _ => false,
    }
}

fn text_document_sync_enabled(raw: Option<&Value>) -> bool {
    match raw {
        Some(Value::Number(num)) => num.as_u64().unwrap_or(0) > 0,
        Some(Value::Object(obj)) => obj
            .get("openClose")
            .and_then(Value::as_bool)
            .unwrap_or(true),
        _ => false,
    }
}

impl AdvertisedLspCapabilities {
    pub fn from_server_capabilities(server_caps: &Value) -> Self {
        let caps = server_caps.get("capabilities").unwrap_or(server_caps);
        let explicit_diag = caps.get("diagnosticProvider");
        let diagnostics = if matches!(explicit_diag, Some(Value::Bool(false))) {
            false
        } else {
            capability_flag_enabled(explicit_diag)
                || text_document_sync_enabled(caps.get("textDocumentSync"))
        };
        Self {
            definition: capability_flag_enabled(caps.get("definitionProvider")),
            references: capability_flag_enabled(caps.get("referencesProvider")),
            hover: capability_flag_enabled(caps.get("hoverProvider")),
            document_symbols: capability_flag_enabled(caps.get("documentSymbolProvider")),
            workspace_symbols: capability_flag_enabled(caps.get("workspaceSymbolProvider")),
            diagnostics,
            type_definition: capability_flag_enabled(caps.get("typeDefinitionProvider")),
        }
    }

    pub const fn supports(self, op: LspCapabilityOp) -> bool {
        match op {
            LspCapabilityOp::Definition => self.definition,
            LspCapabilityOp::References => self.references,
            LspCapabilityOp::Hover => self.hover,
            LspCapabilityOp::DocumentSymbols => self.document_symbols,
            LspCapabilityOp::WorkspaceSymbols => self.workspace_symbols,
            LspCapabilityOp::Diagnostics => self.diagnostics,
            LspCapabilityOp::TypeDefinition => self.type_definition,
            LspCapabilityOp::Impact => self.definition && self.references,
        }
    }

    #[cfg(test)]
    fn exposed_tool_names(self) -> Vec<&'static str> {
        let mut tools = Vec::new();
        for op in [
            LspCapabilityOp::Definition,
            LspCapabilityOp::References,
            LspCapabilityOp::Hover,
            LspCapabilityOp::DocumentSymbols,
            LspCapabilityOp::WorkspaceSymbols,
            LspCapabilityOp::Diagnostics,
            LspCapabilityOp::TypeDefinition,
            LspCapabilityOp::Impact,
        ] {
            if self.supports(op) {
                tools.push(op.tool_name());
            }
        }
        tools
    }
}

fn classify_entry_language(file_name: &str) -> Option<LspLanguage> {
    match file_name {
        "Cargo.toml" => Some(LspLanguage::Rust),
        "tsconfig.json" | "package.json" => Some(LspLanguage::TypeScript),
        "build.gradle" | "build.gradle.kts" | "settings.gradle" | "settings.gradle.kts" => {
            Some(LspLanguage::Kotlin)
        }
        "Package.swift" => Some(LspLanguage::Swift),
        _ => {
            let ext = Path::new(file_name).extension().and_then(|e| e.to_str())?;
            match ext {
                "rs" => Some(LspLanguage::Rust),
                "ts" | "tsx" | "mts" | "cts" => Some(LspLanguage::TypeScript),
                "kt" | "kts" => Some(LspLanguage::Kotlin),
                "swift" => Some(LspLanguage::Swift),
                _ => None,
            }
        }
    }
}

fn should_skip_language_scan_dir(name: &str) -> bool {
    name.starts_with('.')
        || matches!(
            name,
            "node_modules" | "target" | "build" | "dist" | "vendor" | "out"
        )
}

pub fn detect_worktree_languages(
    worktree_root: &Path,
    running: &BTreeMap<LspLanguage, AdvertisedLspCapabilities>,
) -> Vec<LspLanguage> {
    let mut detected = [false; 4];
    let mark = |flags: &mut [bool; 4], lang: LspLanguage| match lang {
        LspLanguage::Rust => flags[0] = true,
        LspLanguage::TypeScript => flags[1] = true,
        LspLanguage::Kotlin => flags[2] = true,
        LspLanguage::Swift => flags[3] = true,
    };

    for &lang in running.keys() {
        mark(&mut detected, lang);
    }

    let mut queue: VecDeque<(PathBuf, u8)> = VecDeque::new();
    queue.push_back((worktree_root.to_path_buf(), 0));
    let mut scanned = 0usize;
    let mut truncated_scan = false;
    while let Some((dir, depth)) = queue.pop_front() {
        if detected.iter().all(|v| *v) {
            break;
        }
        if scanned >= MAX_LANGUAGE_SCAN_ENTRIES {
            truncated_scan = true;
            break;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if detected.iter().all(|v| *v) {
                break;
            }
            if scanned >= MAX_LANGUAGE_SCAN_ENTRIES {
                truncated_scan = true;
                break;
            }
            scanned += 1;
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_symlink() {
                continue;
            }
            let Some(name) = entry.file_name().to_str().map(ToOwned::to_owned) else {
                continue;
            };
            if file_type.is_file() {
                if let Some(lang) = classify_entry_language(&name) {
                    mark(&mut detected, lang);
                }
            } else if file_type.is_dir() && depth < 2 && !should_skip_language_scan_dir(&name) {
                queue.push_back((entry.path(), depth + 1));
            }
        }
    }

    if truncated_scan {
        return ALL_LSP_LANGUAGES.to_vec();
    }

    let mut out = Vec::new();
    for (idx, lang) in ALL_LSP_LANGUAGES.iter().copied().enumerate() {
        if detected[idx] {
            out.push(lang);
        }
    }
    if out.is_empty() {
        ALL_LSP_LANGUAGES.to_vec()
    } else {
        out
    }
}

pub fn allowed_languages_for_op(
    applicable_languages: &[LspLanguage],
    running_caps: &BTreeMap<LspLanguage, AdvertisedLspCapabilities>,
    op: LspCapabilityOp,
) -> Vec<&'static str> {
    applicable_languages
        .iter()
        .copied()
        .filter(|lang| running_caps.get(lang).is_none_or(|caps| caps.supports(op)))
        .map(LspLanguage::as_str)
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LspEvidenceStatus {
    Ok,
    Unsupported,
    DisabledFallback,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BoundedEvidenceLimits {
    pub max_items: usize,
    pub max_snippet_lines: usize,
    pub max_snippet_bytes: usize,
    pub max_total_snippet_bytes: usize,
}

impl Default for BoundedEvidenceLimits {
    fn default() -> Self {
        Self {
            max_items: 25,
            max_snippet_lines: 5,
            max_snippet_bytes: 512,
            max_total_snippet_bytes: 4096,
        }
    }
}

impl BoundedEvidenceLimits {
    pub fn clamped_from_args(args: &serde_json::Map<String, Value>) -> Self {
        let base = Self::default();
        let max_items = args
            .get("maxItems")
            .and_then(Value::as_u64)
            .and_then(|v| usize::try_from(v).ok())
            .map(|v| v.clamp(1, base.max_items))
            .unwrap_or(base.max_items);
        let max_snippet_lines = args
            .get("maxSnippetLines")
            .and_then(Value::as_u64)
            .and_then(|v| usize::try_from(v).ok())
            .map(|v| v.clamp(1, base.max_snippet_lines))
            .unwrap_or(base.max_snippet_lines);
        let max_snippet_bytes = args
            .get("maxSnippetBytes")
            .and_then(Value::as_u64)
            .and_then(|v| usize::try_from(v).ok())
            .map(|v| v.clamp(16, base.max_snippet_bytes))
            .unwrap_or(base.max_snippet_bytes);
        Self {
            max_items,
            max_snippet_lines,
            max_snippet_bytes,
            max_total_snippet_bytes: base.max_total_snippet_bytes,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct BufferTextSnapshot<'a> {
    pub path: &'a str,
    pub text: &'a str,
}

#[derive(Debug, Clone, Copy)]
pub struct EvidenceBuildContext<'a> {
    pub root: &'a CanonicalWorktreeRoot,
    pub caps: AdvertisedLspCapabilities,
    pub disabled: bool,
    pub limits: BoundedEvidenceLimits,
    pub buffer_override: Option<BufferTextSnapshot<'a>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoundedLocationEvidence {
    pub relative_path: String,
    pub file_sha256: String,
    pub range: NormalizedRange,
    pub snippet: String,
    pub snippet_truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoundedSymbolEvidence {
    pub name: String,
    pub kind: u64,
    pub container_name: Option<String>,
    pub relative_path: String,
    pub file_sha256: String,
    pub range: NormalizedRange,
    pub snippet: String,
    pub snippet_truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoundedDiagnosticEvidence {
    pub relative_path: String,
    pub file_sha256: String,
    pub severity: u64,
    pub code: Option<String>,
    pub diagnostic_source: Option<String>,
    pub message: String,
    pub range: NormalizedRange,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoundedHoverEvidence {
    pub relative_path: String,
    pub file_sha256: String,
    pub line: u32,
    pub character: u32,
    pub contents: String,
    pub contents_truncated: bool,
    pub snippet: String,
    pub snippet_truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LspEvidenceEnvelope<T> {
    pub source: String,
    pub status: LspEvidenceStatus,
    pub operation: LspCapabilityOp,
    pub items: Vec<T>,
    pub total_count: usize,
    pub truncated: bool,
    pub omitted_count: usize,
    pub rejected_out_of_scope_count: usize,
    pub fallback_tools: Vec<String>,
}

impl<T> LspEvidenceEnvelope<T> {
    pub fn unsupported(operation: LspCapabilityOp) -> Self {
        Self {
            source: LSP_EVIDENCE_SOURCE.to_string(),
            status: LspEvidenceStatus::Unsupported,
            operation,
            items: Vec::new(),
            total_count: 0,
            truncated: false,
            omitted_count: 0,
            rejected_out_of_scope_count: 0,
            fallback_tools: LSP_FALLBACK_TOOLS
                .iter()
                .map(|tool| (*tool).to_string())
                .collect(),
        }
    }

    pub fn disabled_fallback(operation: LspCapabilityOp) -> Self {
        Self {
            source: LSP_EVIDENCE_SOURCE.to_string(),
            status: LspEvidenceStatus::DisabledFallback,
            operation,
            items: Vec::new(),
            total_count: 0,
            truncated: false,
            omitted_count: 0,
            rejected_out_of_scope_count: 0,
            fallback_tools: LSP_FALLBACK_TOOLS
                .iter()
                .map(|tool| (*tool).to_string())
                .collect(),
        }
    }
}

pub fn validate_readonly_evidence_request(
    tool_name: &str,
    raw_method: Option<&str>,
) -> Result<LspCapabilityOp, LspError> {
    if let Some(method) = raw_method {
        validate_readonly_method(method)?;
    }
    let trimmed = tool_name.trim();
    if !ALLOWLISTED_READ_TOOLS.contains(&trimmed) {
        return Err(LspError::new(
            StatusCode::FORBIDDEN,
            "lsp_write_forbidden",
            format!("Tool `{trimmed}` is not allowlisted on read-only afdesk_lsp bridge"),
        ));
    }
    LspCapabilityOp::from_tool_name(trimmed).ok_or_else(|| {
        LspError::new(
            StatusCode::FORBIDDEN,
            "lsp_write_forbidden",
            format!("Tool `{trimmed}` is not allowlisted on read-only afdesk_lsp bridge"),
        )
    })
}

pub fn evaluate_lsp_read_gate(
    disabled: bool,
    caps: AdvertisedLspCapabilities,
    op: LspCapabilityOp,
) -> LspEvidenceStatus {
    if disabled {
        return LspEvidenceStatus::DisabledFallback;
    }
    if !caps.supports(op) {
        return LspEvidenceStatus::Unsupported;
    }
    LspEvidenceStatus::Ok
}

struct ValidatedScopedFile {
    resolved_path: PathBuf,
    relative_path: String,
}

struct CachedFileEvidence {
    relative_path: String,
    sha256: String,
    lines: Vec<String>,
}

struct ResolvedBufferOverride {
    canonical_path: PathBuf,
    oversized: bool,
    evidence: Option<CachedFileEvidence>,
}

struct ScopedEvidenceFileCache<'a> {
    root: &'a CanonicalWorktreeRoot,
    buffer_override: Option<ResolvedBufferOverride>,
    validated: HashMap<String, Option<ValidatedScopedFile>>,
    materialized: HashMap<PathBuf, Option<CachedFileEvidence>>,
    #[cfg(test)]
    disk_reads: usize,
}

impl<'a> ScopedEvidenceFileCache<'a> {
    pub fn new(
        root: &'a CanonicalWorktreeRoot,
        buffer_override: Option<BufferTextSnapshot<'_>>,
    ) -> Self {
        let resolved_override = buffer_override.and_then(|snap| {
            let resolved = root.resolve_document(snap.path).ok()?;
            let rel = resolved.strip_prefix(root.path()).ok()?;
            let rel_str = normalize_rel_path(rel);
            let bytes = snap.text.as_bytes();
            if bytes.len() as u64 > MAX_EVIDENCE_FILE_BYTES {
                return Some(ResolvedBufferOverride {
                    canonical_path: resolved,
                    oversized: true,
                    evidence: None,
                });
            }
            let sha256 = sha256_hex(bytes);
            let lines = snap.text.lines().map(ToString::to_string).collect();
            Some(ResolvedBufferOverride {
                canonical_path: resolved,
                oversized: false,
                evidence: Some(CachedFileEvidence {
                    relative_path: rel_str,
                    sha256,
                    lines,
                }),
            })
        });
        Self {
            root,
            buffer_override: resolved_override,
            validated: HashMap::new(),
            materialized: HashMap::new(),
            #[cfg(test)]
            disk_reads: 0,
        }
    }

    fn validate(&mut self, raw_path: &str) -> Option<&ValidatedScopedFile> {
        if !self.validated.contains_key(raw_path) {
            let entry = self.validate_uncached(raw_path);
            self.validated.insert(raw_path.to_string(), entry);
        }
        self.validated.get(raw_path).and_then(Option::as_ref)
    }

    fn validate_uncached(&self, raw_path: &str) -> Option<ValidatedScopedFile> {
        let resolved = self.root.resolve_document(raw_path).ok()?;
        let rel = resolved.strip_prefix(self.root.path()).ok()?;
        let relative_path = normalize_rel_path(rel);
        if let Some(ov) = self.buffer_override.as_ref()
            && ov.canonical_path == resolved
        {
            if ov.oversized {
                return None;
            }
            return Some(ValidatedScopedFile {
                resolved_path: resolved,
                relative_path,
            });
        }
        let meta = fs::metadata(&resolved).ok()?;
        if !meta.is_file() || meta.len() > MAX_EVIDENCE_FILE_BYTES {
            return None;
        }
        Some(ValidatedScopedFile {
            resolved_path: resolved,
            relative_path,
        })
    }

    fn materialize(
        &mut self,
        resolved_path: &Path,
        relative_path: &str,
    ) -> Option<&CachedFileEvidence> {
        if let Some(ov) = self.buffer_override.as_ref()
            && ov.canonical_path == resolved_path
        {
            return ov.evidence.as_ref();
        }
        if !self.materialized.contains_key(resolved_path) {
            let loaded = match fs::read(resolved_path) {
                Ok(bytes) => {
                    #[cfg(test)]
                    {
                        self.disk_reads += 1;
                    }
                    if bytes.len() as u64 > MAX_EVIDENCE_FILE_BYTES {
                        None
                    } else {
                        let sha256 = sha256_hex(&bytes);
                        let text = String::from_utf8_lossy(&bytes);
                        let lines = text.lines().map(ToString::to_string).collect();
                        Some(CachedFileEvidence {
                            relative_path: relative_path.to_string(),
                            sha256,
                            lines,
                        })
                    }
                }
                Err(_) => None,
            };
            self.materialized
                .insert(resolved_path.to_path_buf(), loaded);
        }
        self.materialized
            .get(resolved_path)
            .and_then(Option::as_ref)
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

fn normalize_rel_path(path: &Path) -> String {
    path.components()
        .filter_map(|c| c.as_os_str().to_str())
        .collect::<Vec<_>>()
        .join("/")
}

fn truncate_utf8(raw: &str, max_bytes: usize) -> (String, bool) {
    if raw.len() <= max_bytes {
        return (raw.to_string(), false);
    }
    let mut end_idx = max_bytes;
    while end_idx > 0 && !raw.is_char_boundary(end_idx) {
        end_idx -= 1;
    }
    (raw[..end_idx].to_string(), true)
}

fn extract_bounded_snippet(
    lines: &[String],
    range: &NormalizedRange,
    max_lines: usize,
    max_bytes: usize,
) -> (String, bool) {
    if lines.is_empty() || max_lines == 0 || max_bytes == 0 {
        return (String::new(), false);
    }
    let start = usize::try_from(range.start_line)
        .unwrap_or(0)
        .min(lines.len().saturating_sub(1));
    let requested_end = usize::try_from(range.end_line)
        .unwrap_or(start)
        .max(start)
        .min(lines.len().saturating_sub(1));
    let capped_end = requested_end.min(start.saturating_add(max_lines.saturating_sub(1)));
    let mut truncated = capped_end < requested_end;

    let mut out = String::new();
    for (idx, line) in lines[start..=capped_end].iter().enumerate() {
        let redacted_line = redact_sensitive_text_untruncated(line);
        if idx > 0 {
            if out.len() + 1 > max_bytes {
                truncated = true;
                break;
            }
            out.push('\n');
        }
        let remaining = max_bytes.saturating_sub(out.len());
        if redacted_line.len() <= remaining {
            out.push_str(&redacted_line);
        } else {
            let (prefix, _) = truncate_utf8(&redacted_line, remaining);
            out.push_str(&prefix);
            truncated = true;
            break;
        }
    }
    (out, truncated)
}

fn build_bounded_location_evidence_with_cache(
    ctx: &EvidenceBuildContext<'_>,
    operation: LspCapabilityOp,
    locations: &[NormalizedLocation],
    cache: &mut ScopedEvidenceFileCache<'_>,
) -> LspEvidenceEnvelope<BoundedLocationEvidence> {
    match evaluate_lsp_read_gate(ctx.disabled, ctx.caps, operation) {
        LspEvidenceStatus::DisabledFallback => {
            return LspEvidenceEnvelope::disabled_fallback(operation);
        }
        LspEvidenceStatus::Unsupported => return LspEvidenceEnvelope::unsupported(operation),
        LspEvidenceStatus::Ok => {}
    }

    let mut items = Vec::new();
    let mut rejected = 0usize;
    let mut valid_total = 0usize;
    let mut snippet_bytes_used = 0usize;

    for loc in locations {
        let Some(validated) = cache.validate(&loc.path) else {
            rejected += 1;
            continue;
        };
        if items.len() >= ctx.limits.max_items {
            valid_total += 1;
            continue;
        }
        let resolved_path = validated.resolved_path.clone();
        let relative_path = validated.relative_path.clone();
        let Some(file) = cache.materialize(&resolved_path, &relative_path) else {
            rejected += 1;
            continue;
        };
        valid_total += 1;
        let budget_left = ctx
            .limits
            .max_total_snippet_bytes
            .saturating_sub(snippet_bytes_used);
        let item_budget = ctx.limits.max_snippet_bytes.min(budget_left);
        let (snippet, snippet_truncated) = extract_bounded_snippet(
            &file.lines,
            &loc.range,
            ctx.limits.max_snippet_lines,
            item_budget,
        );
        snippet_bytes_used = snippet_bytes_used.saturating_add(snippet.len());
        items.push(BoundedLocationEvidence {
            relative_path: file.relative_path.clone(),
            file_sha256: file.sha256.clone(),
            range: loc.range.clone(),
            snippet,
            snippet_truncated,
        });
    }

    let omitted_count = valid_total.saturating_sub(items.len());
    LspEvidenceEnvelope {
        source: LSP_EVIDENCE_SOURCE.to_string(),
        status: LspEvidenceStatus::Ok,
        operation,
        items,
        total_count: valid_total,
        truncated: omitted_count > 0,
        omitted_count,
        rejected_out_of_scope_count: rejected,
        fallback_tools: Vec::new(),
    }
}

pub fn build_bounded_location_evidence(
    ctx: &EvidenceBuildContext<'_>,
    operation: LspCapabilityOp,
    locations: &[NormalizedLocation],
) -> LspEvidenceEnvelope<BoundedLocationEvidence> {
    let mut cache = ScopedEvidenceFileCache::new(ctx.root, ctx.buffer_override);
    build_bounded_location_evidence_with_cache(ctx, operation, locations, &mut cache)
}

fn build_bounded_symbol_evidence_with_cache(
    ctx: &EvidenceBuildContext<'_>,
    operation: LspCapabilityOp,
    symbols: &[NormalizedSymbol],
    cache: &mut ScopedEvidenceFileCache<'_>,
) -> LspEvidenceEnvelope<BoundedSymbolEvidence> {
    match evaluate_lsp_read_gate(ctx.disabled, ctx.caps, operation) {
        LspEvidenceStatus::DisabledFallback => {
            return LspEvidenceEnvelope::disabled_fallback(operation);
        }
        LspEvidenceStatus::Unsupported => return LspEvidenceEnvelope::unsupported(operation),
        LspEvidenceStatus::Ok => {}
    }

    let mut items = Vec::new();
    let mut rejected = 0usize;
    let mut valid_total = 0usize;
    let mut snippet_bytes_used = 0usize;

    for sym in symbols {
        let Some(validated) = cache.validate(&sym.path) else {
            rejected += 1;
            continue;
        };
        if items.len() >= ctx.limits.max_items {
            valid_total += 1;
            continue;
        }
        let resolved_path = validated.resolved_path.clone();
        let relative_path = validated.relative_path.clone();
        let Some(file) = cache.materialize(&resolved_path, &relative_path) else {
            rejected += 1;
            continue;
        };
        valid_total += 1;
        let budget_left = ctx
            .limits
            .max_total_snippet_bytes
            .saturating_sub(snippet_bytes_used);
        let item_budget = ctx.limits.max_snippet_bytes.min(budget_left);
        let (snippet, snippet_truncated) = extract_bounded_snippet(
            &file.lines,
            &sym.range,
            ctx.limits.max_snippet_lines,
            item_budget,
        );
        snippet_bytes_used = snippet_bytes_used.saturating_add(snippet.len());
        items.push(BoundedSymbolEvidence {
            name: sym.name.clone(),
            kind: sym.kind,
            container_name: sym.container_name.clone(),
            relative_path: file.relative_path.clone(),
            file_sha256: file.sha256.clone(),
            range: sym.range.clone(),
            snippet,
            snippet_truncated,
        });
    }

    let omitted_count = valid_total.saturating_sub(items.len());
    LspEvidenceEnvelope {
        source: LSP_EVIDENCE_SOURCE.to_string(),
        status: LspEvidenceStatus::Ok,
        operation,
        items,
        total_count: valid_total,
        truncated: omitted_count > 0,
        omitted_count,
        rejected_out_of_scope_count: rejected,
        fallback_tools: Vec::new(),
    }
}

pub fn build_bounded_symbol_evidence(
    ctx: &EvidenceBuildContext<'_>,
    operation: LspCapabilityOp,
    symbols: &[NormalizedSymbol],
) -> LspEvidenceEnvelope<BoundedSymbolEvidence> {
    let mut cache = ScopedEvidenceFileCache::new(ctx.root, ctx.buffer_override);
    build_bounded_symbol_evidence_with_cache(ctx, operation, symbols, &mut cache)
}

fn build_bounded_diagnostic_evidence_with_cache(
    ctx: &EvidenceBuildContext<'_>,
    diagnostics: &[NormalizedDiagnostic],
    cache: &mut ScopedEvidenceFileCache<'_>,
) -> LspEvidenceEnvelope<BoundedDiagnosticEvidence> {
    let operation = LspCapabilityOp::Diagnostics;
    match evaluate_lsp_read_gate(ctx.disabled, ctx.caps, operation) {
        LspEvidenceStatus::DisabledFallback => {
            return LspEvidenceEnvelope::disabled_fallback(operation);
        }
        LspEvidenceStatus::Unsupported => return LspEvidenceEnvelope::unsupported(operation),
        LspEvidenceStatus::Ok => {}
    }

    let mut items = Vec::new();
    let mut rejected = 0usize;
    let mut valid_total = 0usize;

    for diag in diagnostics {
        let Some(validated) = cache.validate(&diag.path) else {
            rejected += 1;
            continue;
        };
        if items.len() >= ctx.limits.max_items {
            valid_total += 1;
            continue;
        }
        let resolved_path = validated.resolved_path.clone();
        let relative_path = validated.relative_path.clone();
        let Some(file) = cache.materialize(&resolved_path, &relative_path) else {
            rejected += 1;
            continue;
        };
        valid_total += 1;
        let redacted_msg = redact_sensitive_text_untruncated(&diag.message);
        let (message, _) = truncate_utf8(&redacted_msg, ctx.limits.max_snippet_bytes);
        items.push(BoundedDiagnosticEvidence {
            relative_path: file.relative_path.clone(),
            file_sha256: file.sha256.clone(),
            severity: diag.severity,
            code: diag.code.clone(),
            diagnostic_source: diag.source.clone(),
            message,
            range: diag.range.clone(),
        });
    }

    let omitted_count = valid_total.saturating_sub(items.len());
    LspEvidenceEnvelope {
        source: LSP_EVIDENCE_SOURCE.to_string(),
        status: LspEvidenceStatus::Ok,
        operation,
        items,
        total_count: valid_total,
        truncated: omitted_count > 0,
        omitted_count,
        rejected_out_of_scope_count: rejected,
        fallback_tools: Vec::new(),
    }
}

pub fn build_bounded_diagnostic_evidence(
    ctx: &EvidenceBuildContext<'_>,
    diagnostics: &[NormalizedDiagnostic],
) -> LspEvidenceEnvelope<BoundedDiagnosticEvidence> {
    let mut cache = ScopedEvidenceFileCache::new(ctx.root, ctx.buffer_override);
    build_bounded_diagnostic_evidence_with_cache(ctx, diagnostics, &mut cache)
}

#[derive(Debug, Clone, Copy)]
pub struct HoverEvidenceInput<'a> {
    pub path: Option<&'a str>,
    pub line: u32,
    pub character: u32,
    pub hover_text: Option<&'a str>,
}

pub fn build_bounded_hover_evidence(
    ctx: &EvidenceBuildContext<'_>,
    input: HoverEvidenceInput<'_>,
) -> LspEvidenceEnvelope<BoundedHoverEvidence> {
    let operation = LspCapabilityOp::Hover;
    match evaluate_lsp_read_gate(ctx.disabled, ctx.caps, operation) {
        LspEvidenceStatus::DisabledFallback => {
            return LspEvidenceEnvelope::disabled_fallback(operation);
        }
        LspEvidenceStatus::Unsupported => return LspEvidenceEnvelope::unsupported(operation),
        LspEvidenceStatus::Ok => {}
    }

    let Some(raw_hover) = input.hover_text.map(str::trim).filter(|s| !s.is_empty()) else {
        return LspEvidenceEnvelope {
            source: LSP_EVIDENCE_SOURCE.to_string(),
            status: LspEvidenceStatus::Ok,
            operation,
            items: Vec::new(),
            total_count: 0,
            truncated: false,
            omitted_count: 0,
            rejected_out_of_scope_count: 0,
            fallback_tools: Vec::new(),
        };
    };

    let Some(raw_path) = input.path else {
        return LspEvidenceEnvelope {
            source: LSP_EVIDENCE_SOURCE.to_string(),
            status: LspEvidenceStatus::Ok,
            operation,
            items: Vec::new(),
            total_count: 0,
            truncated: false,
            omitted_count: 0,
            rejected_out_of_scope_count: 1,
            fallback_tools: Vec::new(),
        };
    };

    let mut cache = ScopedEvidenceFileCache::new(ctx.root, ctx.buffer_override);
    let Some(validated) = cache.validate(raw_path) else {
        return LspEvidenceEnvelope {
            source: LSP_EVIDENCE_SOURCE.to_string(),
            status: LspEvidenceStatus::Ok,
            operation,
            items: Vec::new(),
            total_count: 0,
            truncated: false,
            omitted_count: 0,
            rejected_out_of_scope_count: 1,
            fallback_tools: Vec::new(),
        };
    };
    let resolved_path = validated.resolved_path.clone();
    let relative_path = validated.relative_path.clone();
    let Some(file) = cache.materialize(&resolved_path, &relative_path) else {
        return LspEvidenceEnvelope {
            source: LSP_EVIDENCE_SOURCE.to_string(),
            status: LspEvidenceStatus::Ok,
            operation,
            items: Vec::new(),
            total_count: 0,
            truncated: false,
            omitted_count: 0,
            rejected_out_of_scope_count: 1,
            fallback_tools: Vec::new(),
        };
    };

    let redacted_hover = redact_sensitive_text_untruncated(raw_hover);
    let hover_cap = MAX_HOVER_BYTES.min(ctx.limits.max_total_snippet_bytes);
    let (contents, contents_truncated) = truncate_utf8(&redacted_hover, hover_cap);
    let range = NormalizedRange {
        start_line: input.line,
        start_character: input.character,
        end_line: input.line,
        end_character: input.character,
        encoding: "utf-8".to_string(),
    };
    let (snippet, snippet_truncated) = extract_bounded_snippet(
        &file.lines,
        &range,
        ctx.limits.max_snippet_lines,
        ctx.limits.max_snippet_bytes,
    );

    LspEvidenceEnvelope {
        source: LSP_EVIDENCE_SOURCE.to_string(),
        status: LspEvidenceStatus::Ok,
        operation,
        items: vec![BoundedHoverEvidence {
            relative_path: file.relative_path.clone(),
            file_sha256: file.sha256.clone(),
            line: input.line,
            character: input.character,
            contents,
            contents_truncated,
            snippet,
            snippet_truncated,
        }],
        total_count: 1,
        truncated: contents_truncated || snippet_truncated,
        omitted_count: 0,
        rejected_out_of_scope_count: 0,
        fallback_tools: Vec::new(),
    }
}

pub fn build_evidence_value_for_reply(
    root: &CanonicalWorktreeRoot,
    req: &LspReadRequest,
    reply: &LspReadResponse,
    limits: BoundedEvidenceLimits,
) -> Value {
    let op = LspCapabilityOp::from_read_query_kind(reply.operation);
    let caps = if reply.supported {
        reply.advertised_capabilities
    } else {
        AdvertisedLspCapabilities::default()
    };
    let buffer_override = req
        .path
        .as_deref()
        .zip(req.buffer_text.as_deref())
        .map(|(path, text)| BufferTextSnapshot { path, text });
    let ctx = EvidenceBuildContext {
        root,
        caps,
        disabled: false,
        limits,
        buffer_override,
    };
    match op {
        LspCapabilityOp::Definition
        | LspCapabilityOp::References
        | LspCapabilityOp::TypeDefinition => {
            json!(build_bounded_location_evidence(&ctx, op, &reply.locations))
        }
        LspCapabilityOp::Impact => {
            let mut env = json!(build_bounded_location_evidence(&ctx, op, &reply.locations));
            if let (Some(obj), Some(impact)) = (env.as_object_mut(), reply.impact.as_ref()) {
                obj.insert(
                    "impact".to_string(),
                    json!(bound_pre_edit_impact(impact.clone(), limits.max_items)),
                );
            }
            env
        }
        LspCapabilityOp::DocumentSymbols | LspCapabilityOp::WorkspaceSymbols => {
            json!(build_bounded_symbol_evidence(&ctx, op, &reply.symbols))
        }
        LspCapabilityOp::Diagnostics => {
            let mut env = json!(build_bounded_diagnostic_evidence(&ctx, &reply.diagnostics));
            if let (Some(obj), Some(state)) = (env.as_object_mut(), reply.diagnostics_state) {
                obj.insert("diagnosticsState".to_string(), json!(state));
            }
            env
        }
        LspCapabilityOp::Hover => {
            let env = build_bounded_hover_evidence(
                &ctx,
                HoverEvidenceInput {
                    path: req.path.as_deref(),
                    line: req.line.unwrap_or(0),
                    character: req.character.unwrap_or(0),
                    hover_text: reply.hover.as_deref(),
                },
            );
            json!(env)
        }
    }
}

pub fn bound_reply_payload(
    mut reply: LspReadResponse,
    limits: BoundedEvidenceLimits,
) -> LspReadResponse {
    if reply.locations.len() > limits.max_items {
        reply.locations.truncate(limits.max_items);
    }
    if reply.symbols.len() > limits.max_items {
        reply.symbols.truncate(limits.max_items);
    }
    if reply.diagnostics.len() > limits.max_items {
        reply.diagnostics.truncate(limits.max_items);
    }
    for diag in &mut reply.diagnostics {
        let redacted = redact_sensitive_text_untruncated(&diag.message);
        let (bounded, _) = truncate_utf8(&redacted, limits.max_snippet_bytes);
        diag.message = bounded;
    }
    if let Some(hover) = reply.hover.as_deref() {
        let redacted = redact_sensitive_text_untruncated(hover);
        let (bounded, _) = truncate_utf8(&redacted, MAX_HOVER_BYTES);
        reply.hover = Some(bounded);
    }
    reply.impact = reply
        .impact
        .take()
        .map(|impact| bound_pre_edit_impact(impact, limits.max_items));
    reply
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn sample_range(start_line: u32, end_line: u32) -> NormalizedRange {
        NormalizedRange {
            start_line,
            start_character: 0,
            end_line,
            end_character: 10,
            encoding: "utf-16".to_string(),
        }
    }

    fn temp_worktree() -> (std::path::PathBuf, CanonicalWorktreeRoot) {
        let root = std::env::temp_dir().join(format!("af-ls7-ev-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(root.join("src")).expect("mkdir src");
        fs::create_dir_all(root.join(".git")).expect("mkdir .git");
        let mut big_lines = Vec::new();
        for idx in 0..200 {
            big_lines.push(format!("pub fn symbol_line_{idx:03}() {{}}"));
        }
        fs::write(root.join("src/lib.rs"), big_lines.join("\n")).expect("write lib.rs");
        fs::write(root.join(".git/config"), "[core]\n").expect("write .git/config");
        let canonical = CanonicalWorktreeRoot::parse(&root.display().to_string()).expect("root");
        (root, canonical)
    }

    #[test]
    fn capability_filter_exposes_only_supported_tools_and_distinguishes_unsupported_vs_zero_hits() {
        let caps = AdvertisedLspCapabilities::from_server_capabilities(&json!({
            "capabilities": {
                "definitionProvider": true,
                "referencesProvider": false,
                "hoverProvider": { "workDoneProgress": false },
                "documentSymbolProvider": true,
                "workspaceSymbolProvider": false,
                "textDocumentSync": 0
            }
        }));
        assert_eq!(
            caps.exposed_tool_names(),
            vec![TOOL_DEFINITION, TOOL_HOVER, TOOL_DOCUMENT_SYMBOLS]
        );
        assert!(!caps.diagnostics);

        let caps_with_sync = AdvertisedLspCapabilities::from_server_capabilities(&json!({
            "capabilities": {
                "textDocumentSync": 1
            }
        }));
        assert!(caps_with_sync.diagnostics);

        let caps_explicit_false_diag =
            AdvertisedLspCapabilities::from_server_capabilities(&json!({
                "capabilities": {
                    "textDocumentSync": 1,
                    "diagnosticProvider": false
                }
            }));
        assert!(!caps_explicit_false_diag.diagnostics);

        let (dir, root) = temp_worktree();
        let ctx = EvidenceBuildContext {
            root: &root,
            caps,
            disabled: false,
            limits: BoundedEvidenceLimits::default(),
            buffer_override: None,
        };
        let unsupported = build_bounded_location_evidence(&ctx, LspCapabilityOp::References, &[]);
        assert_eq!(unsupported.status, LspEvidenceStatus::Unsupported);
        assert_eq!(unsupported.source, LSP_EVIDENCE_SOURCE);
        assert_eq!(unsupported.fallback_tools, vec!["Read", "Grep", "Glob"]);

        let zero_hits = build_bounded_location_evidence(&ctx, LspCapabilityOp::Definition, &[]);
        assert_eq!(zero_hits.status, LspEvidenceStatus::Ok);
        assert_eq!(zero_hits.total_count, 0);
        assert!(zero_hits.items.is_empty());
        assert!(!zero_hits.truncated);
        assert_eq!(zero_hits.omitted_count, 0);

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn bounded_evidence_hashes_files_caps_snippets_and_blocks_worktree_escapes() {
        let (dir, root) = temp_worktree();
        let outside = dir.parent().expect("parent").join("ls7-outside.rs");
        fs::write(&outside, "secret outside\n").expect("write outside");

        let caps = AdvertisedLspCapabilities {
            definition: true,
            references: true,
            hover: true,
            document_symbols: true,
            workspace_symbols: true,
            diagnostics: true,
            type_definition: true,
        };
        let locs = vec![
            NormalizedLocation {
                path: "src/lib.rs".to_string(),
                range: sample_range(10, 40),
            },
            NormalizedLocation {
                path: "src/lib.rs".to_string(),
                range: sample_range(50, 52),
            },
            NormalizedLocation {
                path: "src/lib.rs".to_string(),
                range: sample_range(80, 81),
            },
            NormalizedLocation {
                path: ".git/config".to_string(),
                range: sample_range(0, 0),
            },
            NormalizedLocation {
                path: "../ls7-outside.rs".to_string(),
                range: sample_range(0, 0),
            },
        ];

        let limits = BoundedEvidenceLimits {
            max_items: 2,
            max_snippet_lines: 3,
            max_snippet_bytes: 256,
            max_total_snippet_bytes: 1024,
        };
        let ctx = EvidenceBuildContext {
            root: &root,
            caps,
            disabled: false,
            limits,
            buffer_override: None,
        };
        let env = build_bounded_location_evidence(&ctx, LspCapabilityOp::References, &locs);
        assert_eq!(env.status, LspEvidenceStatus::Ok);
        assert_eq!(env.source, LSP_EVIDENCE_SOURCE);
        assert_eq!(env.total_count, 3);
        assert_eq!(env.items.len(), 2);
        assert!(env.truncated);
        assert_eq!(env.omitted_count, 1);
        assert_eq!(env.rejected_out_of_scope_count, 2);

        let first = &env.items[0];
        assert_eq!(first.relative_path, "src/lib.rs");
        assert_eq!(first.file_sha256.len(), 64);
        assert!(first.snippet_truncated);
        assert_eq!(first.snippet.lines().count(), 3);
        assert!(first.snippet.contains("symbol_line_010"));
        assert!(!first.snippet.contains("symbol_line_199"));

        let hover_env = build_bounded_hover_evidence(
            &ctx,
            HoverEvidenceInput {
                path: Some("src/lib.rs"),
                line: 10,
                character: 7,
                hover_text: Some("pub fn symbol_line_010()"),
            },
        );
        assert_eq!(hover_env.status, LspEvidenceStatus::Ok);
        assert_eq!(hover_env.items.len(), 1);
        assert_eq!(hover_env.items[0].relative_path, "src/lib.rs");
        assert_eq!(hover_env.items[0].file_sha256.len(), 64);

        let hover_escape = build_bounded_hover_evidence(
            &ctx,
            HoverEvidenceInput {
                path: Some("../ls7-outside.rs"),
                line: 0,
                character: 0,
                hover_text: Some("leaked"),
            },
        );
        assert_eq!(hover_escape.items.len(), 0);
        assert_eq!(hover_escape.rejected_out_of_scope_count, 1);

        let _ = fs::remove_file(outside);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn write_tools_forbidden_and_disabled_flag_returns_fallback_tools() {
        for forbidden_tool in [
            "workspace_apply_edit",
            "lsp_rename",
            "lsp_install",
            "run_command",
            "write_file",
        ] {
            let err = validate_readonly_evidence_request(forbidden_tool, None)
                .expect_err("write/install/command tool must be rejected");
            assert_eq!(err.code, "lsp_write_forbidden");
        }
        let method_err =
            validate_readonly_evidence_request(TOOL_DEFINITION, Some("workspace/applyEdit"))
                .expect_err("write raw method must be rejected");
        assert_eq!(method_err.code, "lsp_write_forbidden");

        let (dir, root) = temp_worktree();
        let caps = AdvertisedLspCapabilities {
            definition: true,
            ..Default::default()
        };
        let ctx = EvidenceBuildContext {
            root: &root,
            caps,
            disabled: true,
            limits: BoundedEvidenceLimits::default(),
            buffer_override: None,
        };
        let disabled = build_bounded_location_evidence(&ctx, LspCapabilityOp::Definition, &[]);
        assert_eq!(disabled.status, LspEvidenceStatus::DisabledFallback);
        assert_eq!(disabled.fallback_tools, vec!["Read", "Grep", "Glob"]);

        let oversized_args = json!({
            "maxItems": 9999,
            "maxSnippetLines": 999,
            "maxSnippetBytes": 999999
        });
        let clamped =
            BoundedEvidenceLimits::clamped_from_args(oversized_args.as_object().expect("obj"));
        assert_eq!(clamped, BoundedEvidenceLimits::default());

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn omitted_results_past_max_items_never_materialize_or_read_file_contents() {
        let (dir, root) = temp_worktree();
        let mut locs = Vec::new();
        for idx in 0..8 {
            let rel = format!("src/file_{idx}.rs");
            fs::write(dir.join(&rel), format!("pub fn item_{idx}() {{}}\n")).expect("write file");
            locs.push(NormalizedLocation {
                path: rel,
                range: sample_range(0, 0),
            });
        }
        locs.push(NormalizedLocation {
            path: "../escaped.rs".to_string(),
            range: sample_range(0, 0),
        });

        let caps = AdvertisedLspCapabilities {
            definition: true,
            references: true,
            hover: true,
            document_symbols: true,
            workspace_symbols: true,
            diagnostics: true,
            type_definition: true,
        };
        let limits = BoundedEvidenceLimits {
            max_items: 2,
            max_snippet_lines: 3,
            max_snippet_bytes: 256,
            max_total_snippet_bytes: 1024,
        };
        let ctx = EvidenceBuildContext {
            root: &root,
            caps,
            disabled: false,
            limits,
            buffer_override: None,
        };
        let mut cache = ScopedEvidenceFileCache::new(&root, None);
        let env = build_bounded_location_evidence_with_cache(
            &ctx,
            LspCapabilityOp::References,
            &locs,
            &mut cache,
        );
        assert_eq!(env.items.len(), 2);
        assert_eq!(env.total_count, 8);
        assert_eq!(env.omitted_count, 6);
        assert!(env.truncated);
        assert_eq!(env.rejected_out_of_scope_count, 1);
        assert_eq!(
            cache.disk_reads, 2,
            "must only read/materialize files up to max_items"
        );
        assert_eq!(cache.materialized.len(), 2);

        let syms: Vec<NormalizedSymbol> = (0..8)
            .map(|idx| NormalizedSymbol {
                name: format!("sym_{idx}"),
                kind: 12,
                container_name: None,
                path: format!("src/file_{idx}.rs"),
                range: sample_range(0, 0),
            })
            .collect();
        let mut sym_cache = ScopedEvidenceFileCache::new(&root, None);
        let sym_env = build_bounded_symbol_evidence_with_cache(
            &ctx,
            LspCapabilityOp::WorkspaceSymbols,
            &syms,
            &mut sym_cache,
        );
        assert_eq!(sym_env.items.len(), 2);
        assert_eq!(sym_env.total_count, 8);
        assert_eq!(sym_env.omitted_count, 6);
        assert_eq!(sym_cache.disk_reads, 2);

        let diags: Vec<NormalizedDiagnostic> = (0..8)
            .map(|idx| NormalizedDiagnostic {
                path: format!("src/file_{idx}.rs"),
                severity: 2,
                code: Some("d".to_string()),
                source: Some("test".to_string()),
                message: format!("diag {idx}"),
                range: sample_range(0, 0),
                generation: 1,
                document_version: Some(1),
            })
            .collect();
        let mut diag_cache = ScopedEvidenceFileCache::new(&root, None);
        let diag_env = build_bounded_diagnostic_evidence_with_cache(&ctx, &diags, &mut diag_cache);
        assert_eq!(diag_env.items.len(), 2);
        assert_eq!(diag_env.total_count, 8);
        assert_eq!(diag_env.omitted_count, 6);
        assert_eq!(diag_cache.disk_reads, 2);

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn buffer_text_override_builds_snippet_and_sha256_from_snapshot_not_stale_disk() {
        let (dir, root) = temp_worktree();
        let other_content = "pub fn other_file_symbol() {}\n";
        fs::write(dir.join("src/other.rs"), other_content).expect("write other.rs");

        let unsaved_buffer = "pub fn unsaved_line_0() {}\npub fn unsaved_line_1() {}\n";
        let expected_buf_sha = sha256_hex(unsaved_buffer.as_bytes());
        let expected_other_sha = sha256_hex(other_content.as_bytes());

        let caps = AdvertisedLspCapabilities {
            definition: true,
            references: true,
            hover: true,
            document_symbols: true,
            workspace_symbols: true,
            diagnostics: true,
            type_definition: true,
        };
        let ctx = EvidenceBuildContext {
            root: &root,
            caps,
            disabled: false,
            limits: BoundedEvidenceLimits::default(),
            buffer_override: Some(BufferTextSnapshot {
                path: "src/lib.rs",
                text: unsaved_buffer,
            }),
        };

        let locs = vec![
            NormalizedLocation {
                path: "src/lib.rs".to_string(),
                range: sample_range(1, 1),
            },
            NormalizedLocation {
                path: "src/other.rs".to_string(),
                range: sample_range(0, 0),
            },
        ];
        let mut cache = ScopedEvidenceFileCache::new(&root, ctx.buffer_override);
        let env = build_bounded_location_evidence_with_cache(
            &ctx,
            LspCapabilityOp::Definition,
            &locs,
            &mut cache,
        );
        assert_eq!(env.items.len(), 2);
        assert_eq!(env.items[0].relative_path, "src/lib.rs");
        assert_eq!(env.items[0].file_sha256, expected_buf_sha);
        assert_eq!(env.items[0].snippet, "pub fn unsaved_line_1() {}");
        assert_eq!(env.items[1].relative_path, "src/other.rs");
        assert_eq!(env.items[1].file_sha256, expected_other_sha);
        assert_eq!(env.items[1].snippet, "pub fn other_file_symbol() {}");
        assert_eq!(
            cache.disk_reads, 1,
            "overridden file must not read stale disk"
        );

        let hover_env = build_bounded_hover_evidence(
            &ctx,
            HoverEvidenceInput {
                path: Some("src/lib.rs"),
                line: 0,
                character: 7,
                hover_text: Some("fn unsaved_line_0()"),
            },
        );
        assert_eq!(hover_env.items.len(), 1);
        assert_eq!(hover_env.items[0].file_sha256, expected_buf_sha);
        assert_eq!(hover_env.items[0].snippet, "pub fn unsaved_line_0() {}");

        let diag_env = build_bounded_diagnostic_evidence(
            &ctx,
            &[NormalizedDiagnostic {
                path: "src/lib.rs".to_string(),
                severity: 1,
                code: Some("e1".to_string()),
                source: Some("test".to_string()),
                message: "unsaved error".to_string(),
                range: sample_range(0, 0),
                generation: 1,
                document_version: Some(1),
            }],
        );
        assert_eq!(diag_env.items.len(), 1);
        assert_eq!(diag_env.items[0].file_sha256, expected_buf_sha);

        let oversized_text = "x".repeat((MAX_EVIDENCE_FILE_BYTES as usize) + 1);
        let oversized_ctx = EvidenceBuildContext {
            root: &root,
            caps,
            disabled: false,
            limits: BoundedEvidenceLimits::default(),
            buffer_override: Some(BufferTextSnapshot {
                path: "src/lib.rs",
                text: &oversized_text,
            }),
        };
        let oversized_env = build_bounded_location_evidence(
            &oversized_ctx,
            LspCapabilityOp::Definition,
            &[NormalizedLocation {
                path: "src/lib.rs".to_string(),
                range: sample_range(0, 0),
            }],
        );
        assert_eq!(oversized_env.items.len(), 0);
        assert_eq!(oversized_env.rejected_out_of_scope_count, 1);

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn multilingual_worktree_preserves_unknown_language_tools_while_filtering_known_unsupported() {
        let (dir, _) = temp_worktree();
        let single_langs = detect_worktree_languages(&dir, &BTreeMap::new());
        assert_eq!(single_langs, vec![LspLanguage::Rust]);

        let partial_rust = AdvertisedLspCapabilities {
            definition: true,
            references: false,
            hover: true,
            document_symbols: true,
            workspace_symbols: false,
            diagnostics: false,
            type_definition: false,
        };
        let mut running = BTreeMap::new();
        running.insert(LspLanguage::Rust, partial_rust);

        assert_eq!(
            allowed_languages_for_op(&single_langs, &running, LspCapabilityOp::Definition),
            vec!["rust"]
        );
        assert!(
            allowed_languages_for_op(&single_langs, &running, LspCapabilityOp::References)
                .is_empty()
        );

        fs::write(dir.join("tsconfig.json"), "{}\n").expect("write tsconfig");
        let multi_langs = detect_worktree_languages(&dir, &running);
        assert_eq!(
            multi_langs,
            vec![LspLanguage::Rust, LspLanguage::TypeScript]
        );

        assert_eq!(
            allowed_languages_for_op(&multi_langs, &running, LspCapabilityOp::Definition),
            vec!["rust", "typescript"]
        );
        assert_eq!(
            allowed_languages_for_op(&multi_langs, &running, LspCapabilityOp::References),
            vec!["typescript"]
        );
        assert_eq!(
            allowed_languages_for_op(&multi_langs, &running, LspCapabilityOp::Diagnostics),
            vec!["typescript"]
        );

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn ls4_type_definition_and_impact_capabilities_tools_and_bounded_reply() {
        let full = AdvertisedLspCapabilities::from_server_capabilities(&json!({
            "capabilities": {
                "definitionProvider": true,
                "referencesProvider": {},
                "typeDefinitionProvider": { "workDoneProgress": false }
            }
        }));
        assert!(full.type_definition);
        assert!(full.supports(LspCapabilityOp::TypeDefinition));
        assert!(full.supports(LspCapabilityOp::Impact));
        assert_eq!(
            full.exposed_tool_names(),
            vec![
                TOOL_DEFINITION,
                TOOL_REFERENCES,
                TOOL_TYPE_DEFINITION,
                TOOL_IMPACT
            ]
        );

        let no_refs = AdvertisedLspCapabilities::from_server_capabilities(&json!({
            "capabilities": { "definitionProvider": true, "typeDefinitionProvider": false }
        }));
        assert!(!no_refs.type_definition);
        assert!(!no_refs.supports(LspCapabilityOp::Impact));
        assert_eq!(no_refs.exposed_tool_names(), vec![TOOL_DEFINITION]);

        let legacy: AdvertisedLspCapabilities = serde_json::from_value(json!({
            "definition": true,
            "references": true,
            "hover": false,
            "documentSymbols": false,
            "workspaceSymbols": false,
            "diagnostics": false
        }))
        .expect("legacy capability payload without typeDefinition");
        assert!(!legacy.type_definition);
        assert!(legacy.supports(LspCapabilityOp::Impact));

        for (tool, op, kind) in [
            (
                TOOL_TYPE_DEFINITION,
                LspCapabilityOp::TypeDefinition,
                ReadQueryKind::TypeDefinition,
            ),
            (TOOL_IMPACT, LspCapabilityOp::Impact, ReadQueryKind::Impact),
        ] {
            assert_eq!(
                validate_readonly_evidence_request(tool, None).ok(),
                Some(op)
            );
            assert_eq!(op.tool_name(), tool);
            assert_eq!(op.to_read_query_kind(), kind);
            assert_eq!(LspCapabilityOp::from_read_query_kind(kind), op);
            let err = validate_readonly_evidence_request(tool, Some("textDocument/rename"))
                .expect_err("rename stays forbidden on new tools");
            assert_eq!(err.code, "lsp_write_forbidden");
        }
        assert!(
            validate_readonly_evidence_request(TOOL_IMPACT, Some("textDocument/typeDefinition"))
                .is_ok()
        );
        assert_eq!(
            evaluate_lsp_read_gate(true, full, LspCapabilityOp::Impact),
            LspEvidenceStatus::DisabledFallback
        );
        assert_eq!(
            evaluate_lsp_read_gate(false, no_refs, LspCapabilityOp::Impact),
            LspEvidenceStatus::Unsupported
        );

        let (dir, root) = temp_worktree();
        let references: Vec<NormalizedLocation> = (0..6)
            .map(|idx| NormalizedLocation {
                path: "src/lib.rs".to_string(),
                range: sample_range(idx * 10, idx * 10),
            })
            .chain(std::iter::once(NormalizedLocation {
                path: "../outside.rs".to_string(),
                range: sample_range(0, 0),
            }))
            .collect();
        let impact = super::super::impact::summarize_pre_edit_impact(
            super::super::impact::PreEditImpactInput {
                origin_path: "src/lib.rs",
                definitions: &references[..3],
                type_definitions: None,
                references: &references[..6],
            },
        );
        let req = LspReadRequest {
            language: LspLanguage::Rust,
            worktree_root: root.path().display().to_string(),
            operation: ReadQueryKind::Impact,
            raw_method: None,
            path: Some("src/lib.rs".to_string()),
            line: Some(0),
            character: Some(7),
            include_declaration: None,
            query: None,
            buffer_text: None,
            timeout_ms: None,
        };
        let reply = LspReadResponse {
            source: LSP_EVIDENCE_SOURCE,
            language: LspLanguage::Rust,
            worktree_root: root.path().display().to_string(),
            operation: ReadQueryKind::Impact,
            supported: true,
            advertised_capabilities: full,
            position_encoding: super::super::jsonrpc::PositionEncoding::Utf16,
            pid: 1,
            locations: references,
            symbols: Vec::new(),
            diagnostics: Vec::new(),
            hover: None,
            diagnostics_generation: None,
            diagnostics_state: None,
            document_version: None,
            impact: Some(impact),
        };
        let limits = BoundedEvidenceLimits {
            max_items: 2,
            ..BoundedEvidenceLimits::default()
        };
        let evidence = build_evidence_value_for_reply(&root, &req, &reply, limits);
        assert_eq!(evidence["status"], json!("ok"));
        assert_eq!(evidence["operation"], json!("impact"));
        assert_eq!(evidence["items"].as_array().map(Vec::len), Some(2));
        assert_eq!(evidence["totalCount"], json!(6));
        assert_eq!(evidence["rejectedOutOfScopeCount"], json!(1));
        assert_eq!(
            evidence["items"][0]["fileSha256"].as_str().map(str::len),
            Some(64)
        );
        assert_eq!(evidence["impact"]["status"], json!("partial"));
        assert_eq!(
            evidence["impact"]["definitions"].as_array().map(Vec::len),
            Some(2)
        );
        assert_eq!(evidence["impact"]["truncated"], json!(true));
        assert_eq!(evidence["impact"]["referenceCount"], json!(6));

        let bounded = bound_reply_payload(reply, limits);
        assert_eq!(bounded.locations.len(), 2);
        let bounded_impact = bounded.impact.expect("impact kept");
        assert_eq!(bounded_impact.definitions.len(), 2);
        assert_eq!(bounded_impact.reference_count, 6);
        assert!(bounded_impact.truncated);

        let unsupported_reply = LspReadResponse {
            supported: false,
            impact: None,
            locations: Vec::new(),
            ..bounded
        };
        let unsupported = build_evidence_value_for_reply(&root, &req, &unsupported_reply, limits);
        assert_eq!(unsupported["status"], json!("unsupported"));
        assert_eq!(
            unsupported["fallbackTools"],
            json!(["Read", "Grep", "Glob"])
        );
        assert!(unsupported.get("impact").is_none());

        let _ = fs::remove_dir_all(dir);
    }
}
