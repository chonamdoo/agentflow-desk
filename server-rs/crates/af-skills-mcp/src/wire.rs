use std::path::{Path, PathBuf};

use af_skill_bundle::registry::ReviewedRelease;
use serde_json::{Value, json};

#[cfg(feature = "sep2640-beta")]
use crate::beta_sep2640;
use crate::catalog::{RpcErr, SkillCatalog};
use crate::mcp_standard;
use crate::receipts::{
    RECEIPT_KIND_DISCOVERY, RECEIPT_KIND_LOAD, SkillInvocationReceipt, SkillReceiptSink,
};
#[cfg(feature = "sep2640-beta")]
use crate::store_native;
use crate::store_source::{StoreSource, parse_native_uri};

pub const SERVER_NAME: &str = "desk-skills";
pub const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const MIN_TTL_MS: u64 = 1_000;
pub const MAX_TTL_MS: u64 = 3_600_000;

/// Returns the `ttlMs` the server actually advertises: the request clamped to `MIN_TTL_MS..=MAX_TTL_MS`.
pub fn clamp_ttl_ms(requested: u64) -> u64 {
    requested.clamp(MIN_TTL_MS, MAX_TTL_MS)
}

/// Who may reuse a cached result: `Public` for stdio, `Private` for token-authenticated HTTP.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CacheScope {
    Public,
    Private,
}

impl CacheScope {
    /// Returns the wire value of the scope.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Public => "public",
            Self::Private => "private",
        }
    }
}

/// Protocol exposure mode for `desk-skills`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtocolMode {
    Unified,
    StandardOnly,
    Sep2640Only,
}

impl ProtocolMode {
    /// Returns the compile-time default protocol mode.
    pub fn compile_default() -> Self {
        if cfg!(feature = "sep2640-beta") {
            Self::Unified
        } else {
            Self::StandardOnly
        }
    }

    /// Returns the CLI identifier string for this mode.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unified => "unified",
            Self::StandardOnly => "standard",
            Self::Sep2640Only => "sep2640-only",
        }
    }
}

/// Validates that the requested `ProtocolMode` is compiled into this binary.
pub fn validate_mode_supported(mode: ProtocolMode) -> Result<(), String> {
    if mode != ProtocolMode::StandardOnly && !cfg!(feature = "sep2640-beta") {
        return Err(format!(
            "Protocol mode '{}' is unavailable because feature 'sep2640-beta' is disabled",
            mode.as_str()
        ));
    }
    Ok(())
}

#[derive(Debug, Clone)]
enum Source {
    Embedded(SkillCatalog),
    Store(StoreSource),
}

const SKILL_READING_METHODS: &[&str] = &[
    "resources/list",
    "resources/read",
    "tools/call",
    "prompts/list",
    "prompts/get",
];

/// Read-only MCP wire dispatcher backed by the embedded catalog or a release store channel.
#[derive(Debug, Clone)]
pub struct SkillsWireState {
    source: Source,
    mode: ProtocolMode,
    ttl_ms: Option<u64>,
    receipts: SkillReceiptSink,
}

impl SkillsWireState {
    /// Builds a verified dispatcher from the embedded reviewed registry in the compile-default mode.
    pub fn from_embedded(only_id: Option<&str>) -> Result<Self, String> {
        Self::from_embedded_with_mode(only_id, ProtocolMode::compile_default())
    }

    /// Builds a verified dispatcher from the embedded reviewed registry in a specific protocol mode.
    pub fn from_embedded_with_mode(
        only_id: Option<&str>,
        mode: ProtocolMode,
    ) -> Result<Self, String> {
        validate_mode_supported(mode)?;
        let catalog = SkillCatalog::from_embedded(only_id)?;
        Ok(Self {
            source: Source::Embedded(catalog),
            mode,
            ttl_ms: None,
            receipts: SkillReceiptSink::in_memory(),
        })
    }

    /// Builds a dispatcher that serves a release store channel, re-reading the channel on every request.
    pub fn from_store(
        dir: &Path,
        channel: &str,
        only_id: Option<&str>,
        mode: ProtocolMode,
    ) -> Result<Self, String> {
        validate_mode_supported(mode)?;
        let store = StoreSource::open(dir, channel, only_id)?;
        Ok(Self {
            source: Source::Store(store),
            mode,
            ttl_ms: None,
            receipts: SkillReceiptSink::in_memory(),
        })
    }

    /// Builds a verified dispatcher from caller-supplied releases in the compile-default mode.
    pub fn from_releases(
        releases: &[ReviewedRelease],
        publish_specs: &[(String, String)],
        only_id: Option<&str>,
        page_size: usize,
    ) -> Result<Self, String> {
        Self::from_releases_with_mode(
            releases,
            publish_specs,
            only_id,
            page_size,
            ProtocolMode::compile_default(),
        )
    }

    /// Builds a verified dispatcher from caller-supplied releases in a specific protocol mode.
    pub fn from_releases_with_mode(
        releases: &[ReviewedRelease],
        publish_specs: &[(String, String)],
        only_id: Option<&str>,
        page_size: usize,
        mode: ProtocolMode,
    ) -> Result<Self, String> {
        validate_mode_supported(mode)?;
        let catalog = SkillCatalog::from_releases(releases, publish_specs, only_id, page_size)?;
        Ok(Self {
            source: Source::Embedded(catalog),
            mode,
            ttl_ms: None,
            receipts: SkillReceiptSink::in_memory(),
        })
    }

    /// Sets pagination page size.
    pub fn with_page_size(mut self, page_size: usize) -> Self {
        self.source = match self.source {
            Source::Embedded(catalog) => Source::Embedded(catalog.with_page_size(page_size)),
            Source::Store(store) => Source::Store(store.with_page_size(page_size)),
        };
        self
    }

    /// Sets the `ttlMs` advertised on complete results, clamped to `MIN_TTL_MS..=MAX_TTL_MS`.
    pub fn with_ttl_ms(mut self, ttl_ms: u64) -> Self {
        self.ttl_ms = Some(clamp_ttl_ms(ttl_ms));
        self
    }

    /// Configures a JSONL file path where server-side skill invocation receipts are appended.
    pub fn with_receipt_log(mut self, path: PathBuf) -> Self {
        self.receipts = SkillReceiptSink::with_jsonl_path(path);
        self
    }

    /// Returns all server-recorded skill invocation receipts observed by this instance.
    pub fn invocation_receipts(&self) -> Vec<SkillInvocationReceipt> {
        self.receipts.snapshot()
    }

    /// Returns the most recent receipt-log persistence error if any occurred.
    pub fn last_receipt_write_error(&self) -> Option<String> {
        self.receipts.last_write_error()
    }

    /// Switches protocol mode after validating compile-time feature support.
    pub fn with_mode(mut self, mode: ProtocolMode) -> Result<Self, String> {
        validate_mode_supported(mode)?;
        self.mode = mode;
        Ok(self)
    }

    /// Returns the active protocol mode.
    pub fn mode(&self) -> ProtocolMode {
        self.mode
    }

    /// Returns ordered canonical URIs currently served by this instance.
    pub fn uris(&self) -> Result<Vec<String>, RpcErr> {
        match &self.source {
            Source::Embedded(catalog) => Ok(catalog.uris().to_vec()),
            Source::Store(store) => Ok(store.snapshot()?.legacy_catalog().uris().to_vec()),
        }
    }

    /// Dispatches one JSON-RPC 2.0 request object with `cacheScope` public, returning `None` for notifications.
    pub fn dispatch_request(&self, req: &Value) -> Option<Value> {
        self.dispatch_request_scoped(req, CacheScope::Public)
    }

    /// Dispatches one JSON-RPC 2.0 request object and stamps complete results with the given `cacheScope`.
    pub fn dispatch_request_scoped(&self, req: &Value, scope: CacheScope) -> Option<Value> {
        let Some(obj) = req.as_object() else {
            return Some(rpc_error(Value::Null, -32600, "Invalid Request"));
        };
        if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
            let id = obj.get("id").cloned().unwrap_or(Value::Null);
            return Some(rpc_error(
                id,
                -32600,
                "Invalid Request: jsonrpc must be 2.0",
            ));
        }
        let Some(method) = obj.get("method").and_then(Value::as_str) else {
            let id = obj.get("id").cloned().unwrap_or(Value::Null);
            return Some(rpc_error(id, -32600, "Invalid Request: missing method"));
        };
        if !obj.contains_key("id") {
            return None;
        }
        let Some(id) = obj.get("id").filter(|v| !v.is_null()).cloned() else {
            return Some(rpc_error(
                Value::Null,
                -32600,
                "Invalid Request: id must not be null",
            ));
        };

        let empty_params = json!({});
        let params = match obj.get("params") {
            None => &empty_params,
            Some(v) if v.is_object() => v,
            Some(_) => {
                return Some(rpc_error(
                    id,
                    -32602,
                    "Invalid params: params must be an object",
                ));
            }
        };

        let result = self.dispatch_method(method, params);

        Some(match result {
            Ok(mut payload) => {
                self.stamp_cache_policy(&mut payload, scope);
                json!({
                "jsonrpc": "2.0",
                    "id": id,
                    "result": payload
                })
            }
            Err((code, message)) => rpc_error(id, code, &message),
        })
    }

    fn stamp_cache_policy(&self, payload: &mut Value, scope: CacheScope) {
        let Some(result) = payload
            .as_object_mut()
            .filter(|obj| obj.get("resultType").and_then(Value::as_str) == Some("complete"))
            .filter(|obj| obj.contains_key("cacheScope"))
        else {
            return;
        };
        result.insert("cacheScope".to_string(), json!(scope.as_str()));
        if let Some(ttl_ms) = self.ttl_ms {
            result.insert("ttlMs".to_string(), json!(ttl_ms));
        }
    }

    fn dispatch_method(&self, method: &str, params: &Value) -> Result<Value, RpcErr> {
        let result = match &self.source {
            Source::Embedded(catalog) => self.dispatch_core(catalog, method, params)?,
            Source::Store(store) => self.dispatch_store(store, method, params)?,
        };
        #[cfg(feature = "sep2640-beta")]
        let final_result = if self.native_enabled() && beta_sep2640::declares_native_protocol(params) {
            beta_sep2640::finalize_native_result(method, result)
        } else {
            result
        };
        #[cfg(not(feature = "sep2640-beta"))]
        let final_result = result;
        self.record_invocation_receipt(method, params, &final_result);
        Ok(final_result)
    }

    fn record_invocation_receipt(&self, method: &str, params: &Value, result: &Value) {
        match method {
            "tools/call" => {
                let tool_name = params.get("name").and_then(Value::as_str).unwrap_or_default();
                let structured = result.get("structuredContent");
                if tool_name == "search_skills" {
                    if let Some(items) = structured
                        .and_then(|s| s.get("skills"))
                        .and_then(Value::as_array)
                    {
                        for item in items {
                            let slug = item.get("id").and_then(Value::as_str).unwrap_or_default();
                            if slug.is_empty() {
                                continue;
                            }
                            let uri = item.get("uri").and_then(Value::as_str);
                            let sha256 = item
                                .get("treeDigest")
                                .or_else(|| item.get("digest"))
                                .and_then(Value::as_str);
                            self.receipts.record(
                                RECEIPT_KIND_DISCOVERY,
                                "tools/call:search_skills",
                                slug,
                                uri,
                                sha256,
                            );
                        }
                    }
                } else if tool_name == "skills_get"
                    && let Some(skill) = structured.and_then(|s| s.get("skill"))
                {
                    let slug = skill.get("id").and_then(Value::as_str).unwrap_or_default();
                    let uri = skill.get("uri").and_then(Value::as_str);
                    let canonical = self
                        .lookup_canonical_tree_digest(slug, uri)
                        .or_else(|| {
                            skill
                                .get("files")
                                .and_then(Value::as_array)
                                .and_then(|arr| arr.first())
                                .and_then(|f| f.get("digest"))
                                .and_then(Value::as_str)
                                .map(ToString::to_string)
                        });
                    if !slug.is_empty() {
                        self.receipts.record(
                            RECEIPT_KIND_LOAD,
                            "tools/call:skills_get",
                            slug,
                            uri,
                            canonical.as_deref(),
                        );
                    }
                }
            }
            "skills/get" => {
                let slug = result
                    .pointer("/skill/id")
                    .or_else(|| result.pointer("/skill/name"))
                    .or_else(|| result.get("name"))
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let uri = result
                    .pointer("/skill/uri")
                    .or_else(|| result.get("uri"))
                    .or_else(|| params.get("uri"))
                    .and_then(Value::as_str);
                let canonical = self
                    .lookup_canonical_tree_digest(slug, uri)
                    .or_else(|| {
                        result
                            .pointer("/skill/files/0/digest")
                            .or_else(|| result.get("digest"))
                            .and_then(Value::as_str)
                            .map(ToString::to_string)
                    });
                if !slug.is_empty() {
                    self.receipts.record(
                        RECEIPT_KIND_LOAD,
                        "skills/get",
                        slug,
                        uri,
                        canonical.as_deref(),
                    );
                }
            }
            "resources/read" => {
                let uri = params.get("uri").and_then(Value::as_str);
                if let Some(uri_str) = uri {
                    let (slug, sha256) = self.lookup_resource_receipt_meta(uri_str);
                    self.receipts.record(
                        RECEIPT_KIND_LOAD,
                        "resources/read",
                        &slug,
                        Some(uri_str),
                        sha256.as_deref(),
                    );
                }
            }
            _ => {}
        }
    }

    fn lookup_canonical_tree_digest(&self, slug: &str, uri: Option<&str>) -> Option<String> {
        match &self.source {
            Source::Embedded(catalog) => {
                if let Some(u) = uri
                    && let Some(entry) = catalog
                        .get_by_uri(u)
                        .or_else(|| catalog.get_by_native_uri(u))
                {
                    return Some(entry.tree_digest.clone());
                }
                catalog
                    .entries()
                    .into_iter()
                    .find(|e| e.id == slug)
                    .map(|e| e.tree_digest.clone())
            }
            Source::Store(store) => {
                let snapshot = store.snapshot().ok()?;
                if let Some(u) = uri
                    && let Some(parsed) = parse_native_uri(u)
                    && let Ok(skill) = snapshot.retained_skill(parsed.name, parsed.version)
                {
                    return Some(skill.tree_digest());
                }
                let catalog = snapshot.legacy_catalog();
                if let Some(u) = uri
                    && let Some(entry) = catalog
                        .get_by_uri(u)
                        .or_else(|| catalog.get_by_native_uri(u))
                {
                    return Some(entry.tree_digest.clone());
                }
                catalog
                    .entries()
                    .into_iter()
                    .find(|e| e.id == slug)
                    .map(|e| e.tree_digest.clone())
            }
        }
    }

    fn lookup_resource_receipt_meta(&self, uri: &str) -> (String, Option<String>) {
        match &self.source {
            Source::Embedded(catalog) => {
                for entry in catalog.entries() {
                    if entry
                        .files
                        .iter()
                        .any(|f| f.uri == uri || f.native_uri == uri)
                    {
                        return (entry.id.clone(), Some(entry.tree_digest.clone()));
                    }
                }
            }
            Source::Store(store) => {
                if let Ok(snapshot) = store.snapshot() {
                    if let Some(parsed) = parse_native_uri(uri) {
                        let digest = snapshot
                            .retained_skill(parsed.name, parsed.version)
                            .ok()
                            .map(|skill| skill.tree_digest());
                        return (parsed.name.to_string(), digest);
                    }
                    let catalog = snapshot.legacy_catalog();
                    for entry in catalog.entries() {
                        if entry
                            .files
                            .iter()
                            .any(|f| f.uri == uri || f.native_uri == uri)
                        {
                            return (entry.id.clone(), Some(entry.tree_digest.clone()));
                        }
                    }
                }
            }
        }
        let fallback_slug = uri
            .strip_prefix("skill://desk/")
            .and_then(|rest| rest.split('/').next())
            .unwrap_or("unknown")
            .to_string();
        (fallback_slug, None)
    }

    #[cfg(feature = "sep2640-beta")]
    fn native_enabled(&self) -> bool {
        self.mode != ProtocolMode::StandardOnly
    }

    fn dispatch_store(
        &self,
        store: &StoreSource,
        method: &str,
        params: &Value,
    ) -> Result<Value, RpcErr> {
        #[cfg(feature = "sep2640-beta")]
        if self.native_enabled()
            && let Some(native) = store_native_dispatch(store, method, params)
        {
            return native;
        }
        let catalog = if SKILL_READING_METHODS.contains(&method) {
            store.snapshot()?.legacy_catalog()
        } else {
            SkillCatalog::from_entries(Vec::new(), store.page_size())
        };
        self.dispatch_core(&catalog, method, params)
    }

    fn resources_list(&self, catalog: &SkillCatalog, params: &Value) -> Result<Value, RpcErr> {
        #[cfg(feature = "sep2640-beta")]
        if self.native_enabled()
            && let Some(native) = beta_sep2640::try_resources_list(catalog, params)
        {
            return native;
        }
        mcp_standard::handle_resources_list(catalog, params)
    }

    fn resources_read(&self, catalog: &SkillCatalog, params: &Value) -> Result<Value, RpcErr> {
        #[cfg(feature = "sep2640-beta")]
        if self.native_enabled()
            && let Some(native) = beta_sep2640::try_resources_read(catalog, params)
        {
            return native;
        }
        mcp_standard::handle_resources_read(catalog, params)
    }

    fn dispatch_core(
        &self,
        catalog: &SkillCatalog,
        method: &str,
        params: &Value,
    ) -> Result<Value, RpcErr> {
        let expose_tools_and_prompts = self.mode != ProtocolMode::Sep2640Only;

        match method {
            "ping" => Ok(json!({})),
            "initialize" => Ok(self.build_initialize_payload(params, expose_tools_and_prompts)),
            "resources/list" => self.resources_list(catalog, params),
            "resources/templates/list" => Ok(mcp_standard::handle_resources_templates_list()),
            "resources/read" => self.resources_read(catalog, params),
            "tools/list" if expose_tools_and_prompts => Ok(mcp_standard::handle_tools_list()),
            "tools/call" if expose_tools_and_prompts => {
                mcp_standard::handle_tools_call(catalog, params)
            }
            "prompts/list" if expose_tools_and_prompts => {
                mcp_standard::handle_prompts_list(catalog, params)
            }
            "prompts/get" if expose_tools_and_prompts => {
                mcp_standard::handle_prompts_get(catalog, params)
            }
            _ => {
                #[cfg(feature = "sep2640-beta")]
                if self.native_enabled()
                    && let Some(beta_result) = beta_sep2640::try_dispatch(
                        catalog,
                        method,
                        params,
                        SERVER_NAME,
                        SERVER_VERSION,
                        expose_tools_and_prompts,
                    )
                {
                    return beta_result;
                }
                Err((-32601, format!("Method not found: {method}")))
            }
        }
    }

    fn build_initialize_payload(&self, params: &Value, expose_tools_and_prompts: bool) -> Value {
        #[cfg(feature = "sep2640-beta")]
        let (extra_supported, default_version, inject_beta): (
            Option<&str>,
            &str,
            Option<mcp_standard::CapabilityInjector>,
        ) = match self.mode {
            ProtocolMode::Unified => (
                Some(beta_sep2640::BETA_PROTOCOL_VERSION),
                mcp_standard::DEFAULT_STANDARD_PROTOCOL_VERSION,
                Some(beta_sep2640::inject_capabilities),
            ),
            ProtocolMode::Sep2640Only => (
                Some(beta_sep2640::BETA_PROTOCOL_VERSION),
                beta_sep2640::BETA_PROTOCOL_VERSION,
                Some(beta_sep2640::inject_capabilities),
            ),
            ProtocolMode::StandardOnly => {
                (None, mcp_standard::DEFAULT_STANDARD_PROTOCOL_VERSION, None)
            }
        };
        #[cfg(not(feature = "sep2640-beta"))]
        let (extra_supported, default_version, inject_beta): (
            Option<&str>,
            &str,
            Option<mcp_standard::CapabilityInjector>,
        ) = (None, mcp_standard::DEFAULT_STANDARD_PROTOCOL_VERSION, None);

        mcp_standard::initialize_payload(
            params,
            SERVER_NAME,
            SERVER_VERSION,
            expose_tools_and_prompts,
            extra_supported,
            default_version,
            inject_beta,
        )
    }
}

#[cfg(feature = "sep2640-beta")]
fn store_native_dispatch(
    store: &StoreSource,
    method: &str,
    params: &Value,
) -> Option<Result<Value, RpcErr>> {
    match method {
        "skills/list" => Some(store_native::skills_list(store, params)),
        "skills/get" => Some(store_native::skills_get(store, params)),
        "resources/list" if beta_sep2640::declares_native_protocol(params) => {
            Some(store_native::resources_list(store, params))
        }
        "resources/read" => {
            let uri = params.get("uri").and_then(Value::as_str)?;
            store_native::is_native_uri(uri).then(|| store_native::resources_read(store, uri))
        }
        _ => None,
    }
}

fn rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message
        }
    })
}
