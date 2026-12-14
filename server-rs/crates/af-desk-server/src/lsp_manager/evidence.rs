use std::collections::HashMap;
use std::fs;
use std::path::Path;

use af_redact::redact_sensitive_text_untruncated;
use http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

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

const MAX_EVIDENCE_FILE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_HOVER_BYTES: usize = 2048;

const ALLOWLISTED_READ_TOOLS: [&str; 6] = [
    TOOL_DEFINITION,
    TOOL_REFERENCES,
    TOOL_HOVER,
    TOOL_DOCUMENT_SYMBOLS,
    TOOL_WORKSPACE_SYMBOLS,
    TOOL_DIAGNOSTICS,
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
        }
    }

    pub const fn merge(self, other: Self) -> Self {
        Self {
            definition: self.definition || other.definition,
            references: self.references || other.references,
            hover: self.hover || other.hover,
            document_symbols: self.document_symbols || other.document_symbols,
            workspace_symbols: self.workspace_symbols || other.workspace_symbols,
            diagnostics: self.diagnostics || other.diagnostics,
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
        }
    }

    pub fn exposed_tool_names(self) -> Vec<&'static str> {
        let mut tools = Vec::new();
        for op in [
            LspCapabilityOp::Definition,
            LspCapabilityOp::References,
            LspCapabilityOp::Hover,
            LspCapabilityOp::DocumentSymbols,
            LspCapabilityOp::WorkspaceSymbols,
            LspCapabilityOp::Diagnostics,
        ] {
            if self.supports(op) {
                tools.push(op.tool_name());
            }
        }
        tools
    }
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

struct CachedFileEvidence {
    relative_path: String,
    sha256: String,
    lines: Vec<String>,
}

fn load_scoped_file(
    root: &CanonicalWorktreeRoot,
    raw_path: &str,
    cache: &mut HashMap<String, Option<CachedFileEvidence>>,
) -> Option<(String, String, Vec<String>)> {
    if let Some(existing) = cache.get(raw_path) {
        return existing
            .as_ref()
            .map(|c| (c.relative_path.clone(), c.sha256.clone(), c.lines.clone()));
    }
    let loaded = load_scoped_file_uncached(root, raw_path);
    let out = loaded
        .as_ref()
        .map(|c| (c.relative_path.clone(), c.sha256.clone(), c.lines.clone()));
    cache.insert(raw_path.to_string(), loaded);
    out
}

fn load_scoped_file_uncached(
    root: &CanonicalWorktreeRoot,
    raw_path: &str,
) -> Option<CachedFileEvidence> {
    let resolved = root.resolve_document(raw_path).ok()?;
    let rel = resolved.strip_prefix(root.path()).ok()?;
    let rel_str = normalize_rel_path(rel);
    let meta = fs::metadata(&resolved).ok()?;
    if !meta.is_file() || meta.len() > MAX_EVIDENCE_FILE_BYTES {
        return None;
    }
    let bytes = fs::read(&resolved).ok()?;
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    let digest = format!("{:x}", hasher.finalize());
    let text = String::from_utf8_lossy(&bytes);
    let lines = text.lines().map(ToString::to_string).collect();
    Some(CachedFileEvidence {
        relative_path: rel_str,
        sha256: digest,
        lines,
    })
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

pub fn build_bounded_location_evidence(
    root: &CanonicalWorktreeRoot,
    operation: LspCapabilityOp,
    caps: AdvertisedLspCapabilities,
    disabled: bool,
    locations: &[NormalizedLocation],
    limits: BoundedEvidenceLimits,
) -> LspEvidenceEnvelope<BoundedLocationEvidence> {
    match evaluate_lsp_read_gate(disabled, caps, operation) {
        LspEvidenceStatus::DisabledFallback => {
            return LspEvidenceEnvelope::disabled_fallback(operation);
        }
        LspEvidenceStatus::Unsupported => return LspEvidenceEnvelope::unsupported(operation),
        LspEvidenceStatus::Ok => {}
    }

    let mut cache = HashMap::new();
    let mut items = Vec::new();
    let mut rejected = 0usize;
    let mut valid_total = 0usize;
    let mut snippet_bytes_used = 0usize;

    for loc in locations {
        let Some((relative_path, file_sha256, lines)) =
            load_scoped_file(root, &loc.path, &mut cache)
        else {
            rejected += 1;
            continue;
        };
        valid_total += 1;
        if items.len() >= limits.max_items {
            continue;
        }
        let budget_left = limits
            .max_total_snippet_bytes
            .saturating_sub(snippet_bytes_used);
        let item_budget = limits.max_snippet_bytes.min(budget_left);
        let (snippet, snippet_truncated) =
            extract_bounded_snippet(&lines, &loc.range, limits.max_snippet_lines, item_budget);
        snippet_bytes_used = snippet_bytes_used.saturating_add(snippet.len());
        items.push(BoundedLocationEvidence {
            relative_path,
            file_sha256,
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

pub fn build_bounded_symbol_evidence(
    root: &CanonicalWorktreeRoot,
    operation: LspCapabilityOp,
    caps: AdvertisedLspCapabilities,
    disabled: bool,
    symbols: &[NormalizedSymbol],
    limits: BoundedEvidenceLimits,
) -> LspEvidenceEnvelope<BoundedSymbolEvidence> {
    match evaluate_lsp_read_gate(disabled, caps, operation) {
        LspEvidenceStatus::DisabledFallback => {
            return LspEvidenceEnvelope::disabled_fallback(operation);
        }
        LspEvidenceStatus::Unsupported => return LspEvidenceEnvelope::unsupported(operation),
        LspEvidenceStatus::Ok => {}
    }

    let mut cache = HashMap::new();
    let mut items = Vec::new();
    let mut rejected = 0usize;
    let mut valid_total = 0usize;
    let mut snippet_bytes_used = 0usize;

    for sym in symbols {
        let Some((relative_path, file_sha256, lines)) =
            load_scoped_file(root, &sym.path, &mut cache)
        else {
            rejected += 1;
            continue;
        };
        valid_total += 1;
        if items.len() >= limits.max_items {
            continue;
        }
        let budget_left = limits
            .max_total_snippet_bytes
            .saturating_sub(snippet_bytes_used);
        let item_budget = limits.max_snippet_bytes.min(budget_left);
        let (snippet, snippet_truncated) =
            extract_bounded_snippet(&lines, &sym.range, limits.max_snippet_lines, item_budget);
        snippet_bytes_used = snippet_bytes_used.saturating_add(snippet.len());
        items.push(BoundedSymbolEvidence {
            name: sym.name.clone(),
            kind: sym.kind,
            container_name: sym.container_name.clone(),
            relative_path,
            file_sha256,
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

pub fn build_bounded_diagnostic_evidence(
    root: &CanonicalWorktreeRoot,
    caps: AdvertisedLspCapabilities,
    disabled: bool,
    diagnostics: &[NormalizedDiagnostic],
    limits: BoundedEvidenceLimits,
) -> LspEvidenceEnvelope<BoundedDiagnosticEvidence> {
    let operation = LspCapabilityOp::Diagnostics;
    match evaluate_lsp_read_gate(disabled, caps, operation) {
        LspEvidenceStatus::DisabledFallback => {
            return LspEvidenceEnvelope::disabled_fallback(operation);
        }
        LspEvidenceStatus::Unsupported => return LspEvidenceEnvelope::unsupported(operation),
        LspEvidenceStatus::Ok => {}
    }

    let mut cache = HashMap::new();
    let mut items = Vec::new();
    let mut rejected = 0usize;
    let mut valid_total = 0usize;

    for diag in diagnostics {
        let Some((relative_path, file_sha256, _)) = load_scoped_file(root, &diag.path, &mut cache)
        else {
            rejected += 1;
            continue;
        };
        valid_total += 1;
        if items.len() >= limits.max_items {
            continue;
        }
        let redacted_msg = redact_sensitive_text_untruncated(&diag.message);
        let (message, _) = truncate_utf8(&redacted_msg, limits.max_snippet_bytes);
        items.push(BoundedDiagnosticEvidence {
            relative_path,
            file_sha256,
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

#[derive(Debug, Clone, Copy)]
pub struct HoverEvidenceInput<'a> {
    pub path: Option<&'a str>,
    pub line: u32,
    pub character: u32,
    pub hover_text: Option<&'a str>,
}

pub fn build_bounded_hover_evidence(
    root: &CanonicalWorktreeRoot,
    caps: AdvertisedLspCapabilities,
    disabled: bool,
    input: HoverEvidenceInput<'_>,
    limits: BoundedEvidenceLimits,
) -> LspEvidenceEnvelope<BoundedHoverEvidence> {
    let operation = LspCapabilityOp::Hover;
    match evaluate_lsp_read_gate(disabled, caps, operation) {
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

    let mut cache = HashMap::new();
    let Some((relative_path, file_sha256, lines)) = load_scoped_file(root, raw_path, &mut cache)
    else {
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
    let hover_cap = MAX_HOVER_BYTES.min(limits.max_total_snippet_bytes);
    let (contents, contents_truncated) = truncate_utf8(&redacted_hover, hover_cap);
    let range = NormalizedRange {
        start_line: input.line,
        start_character: input.character,
        end_line: input.line,
        end_character: input.character,
        encoding: "utf-8".to_string(),
    };
    let (snippet, snippet_truncated) = extract_bounded_snippet(
        &lines,
        &range,
        limits.max_snippet_lines,
        limits.max_snippet_bytes,
    );

    LspEvidenceEnvelope {
        source: LSP_EVIDENCE_SOURCE.to_string(),
        status: LspEvidenceStatus::Ok,
        operation,
        items: vec![BoundedHoverEvidence {
            relative_path,
            file_sha256,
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
    match op {
        LspCapabilityOp::Definition | LspCapabilityOp::References => {
            let env =
                build_bounded_location_evidence(root, op, caps, false, &reply.locations, limits);
            json!(env)
        }
        LspCapabilityOp::DocumentSymbols | LspCapabilityOp::WorkspaceSymbols => {
            let env = build_bounded_symbol_evidence(root, op, caps, false, &reply.symbols, limits);
            json!(env)
        }
        LspCapabilityOp::Diagnostics => {
            let env =
                build_bounded_diagnostic_evidence(root, caps, false, &reply.diagnostics, limits);
            json!(env)
        }
        LspCapabilityOp::Hover => {
            let env = build_bounded_hover_evidence(
                root,
                caps,
                false,
                HoverEvidenceInput {
                    path: req.path.as_deref(),
                    line: req.line.unwrap_or(0),
                    character: req.character.unwrap_or(0),
                    hover_text: reply.hover.as_deref(),
                },
                limits,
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
        let unsupported = build_bounded_location_evidence(
            &root,
            LspCapabilityOp::References,
            caps,
            false,
            &[],
            BoundedEvidenceLimits::default(),
        );
        assert_eq!(unsupported.status, LspEvidenceStatus::Unsupported);
        assert_eq!(unsupported.source, LSP_EVIDENCE_SOURCE);
        assert_eq!(unsupported.fallback_tools, vec!["Read", "Grep", "Glob"]);

        let zero_hits = build_bounded_location_evidence(
            &root,
            LspCapabilityOp::Definition,
            caps,
            false,
            &[],
            BoundedEvidenceLimits::default(),
        );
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
        let env = build_bounded_location_evidence(
            &root,
            LspCapabilityOp::References,
            caps,
            false,
            &locs,
            limits,
        );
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
            &root,
            caps,
            false,
            HoverEvidenceInput {
                path: Some("src/lib.rs"),
                line: 10,
                character: 7,
                hover_text: Some("pub fn symbol_line_010()"),
            },
            limits,
        );
        assert_eq!(hover_env.status, LspEvidenceStatus::Ok);
        assert_eq!(hover_env.items.len(), 1);
        assert_eq!(hover_env.items[0].relative_path, "src/lib.rs");
        assert_eq!(hover_env.items[0].file_sha256.len(), 64);

        let hover_escape = build_bounded_hover_evidence(
            &root,
            caps,
            false,
            HoverEvidenceInput {
                path: Some("../ls7-outside.rs"),
                line: 0,
                character: 0,
                hover_text: Some("leaked"),
            },
            limits,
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
        let disabled = build_bounded_location_evidence(
            &root,
            LspCapabilityOp::Definition,
            caps,
            true,
            &[],
            BoundedEvidenceLimits::default(),
        );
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
}
