use std::collections::BTreeMap;

use af_skill_bundle::lock::verify_release_bytes;
use af_skill_bundle::registry::{ReviewedRelease, reviewed_releases};
use serde_json::{Map, Value, json};

use crate::publish::load_embedded_publish_config;

pub const MCP_PROTOCOL_VERSION: &str = "2026-07-28";
pub const SKILLS_EXTENSION_KEY: &str = "io.modelcontextprotocol/skills";
pub const SERVER_NAME: &str = "desk-skills";
pub const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Published immutable skill entry exposed over read-only stdio SEP-2640 wire.
#[derive(Debug, Clone)]
pub struct PublishedSkillEntry {
    pub uri: String,
    pub id: String,
    pub version: String,
    pub name: String,
    pub description: String,
    pub raw_text: String,
    pub byte_len: u64,
    pub digest: String,
    pub manifest: Map<String, Value>,
}

/// In-memory read-only SEP-2640 server state derived strictly from verified reviewed releases.
#[derive(Debug, Clone)]
pub struct SkillsWireState {
    allowlist_by_uri: BTreeMap<String, PublishedSkillEntry>,
    ordered_uris: Vec<String>,
    page_size: usize,
}

pub fn canonical_skill_uri(id: &str, version: &str) -> String {
    format!("skill://desk/{id}/{version}/SKILL.md")
}

impl SkillsWireState {
    /// Builds a verified server allowlist from the embedded reviewed registry and publish config.
    pub fn from_embedded(only_id: Option<&str>) -> Result<Self, String> {
        let releases = reviewed_releases().map_err(|e| e.to_string())?;
        let publish_specs = load_embedded_publish_config()?;
        Self::from_releases(releases, &publish_specs, only_id, 50)
    }

    /// Builds a verified server allowlist from caller-supplied reviewed releases and publish specs.
    pub fn from_releases(
        releases: &[ReviewedRelease],
        publish_specs: &[(String, String)],
        only_id: Option<&str>,
        page_size: usize,
    ) -> Result<Self, String> {
        let mut allowlist_by_uri = BTreeMap::new();
        let mut ordered_uris = Vec::new();

        for (pub_id, pub_ver) in publish_specs {
            if let Some(filter) = only_id
                && pub_id != filter
            {
                continue;
            }
            let Some(found) = releases
                .iter()
                .find(|r| &r.id == pub_id && &r.release.version == pub_ver)
            else {
                return Err(format!(
                    "Published skill {pub_id}@{pub_ver} was not found in reviewed registry"
                ));
            };
            if found.release.revoked {
                return Err(format!(
                    "Published skill {pub_id}@{pub_ver} is revoked and cannot be served"
                ));
            }
            let parsed = verify_release_bytes(&found.id, &found.release, found.raw_skill_md)
                .map_err(|e| format!("Embedded release failed verification: {e}"))?;
            let raw_text = std::str::from_utf8(found.raw_skill_md)
                .map_err(|e| format!("SKILL.md UTF-8 error: {e}"))?
                .to_string();
            let uri = canonical_skill_uri(&found.id, &found.release.version);
            let digest = format!("sha256:{}", found.release.files[0].sha256);
            let entry = PublishedSkillEntry {
                uri: uri.clone(),
                id: found.id.clone(),
                version: found.release.version.clone(),
                name: parsed.name.clone(),
                description: parsed.description.clone(),
                raw_text,
                byte_len: found.release.files[0].bytes,
                digest,
                manifest: parsed.raw_frontmatter,
            };
            if allowlist_by_uri.insert(uri.clone(), entry).is_none() {
                ordered_uris.push(uri);
            }
        }

        if ordered_uris.is_empty() {
            return Err("No active reviewed skills selected for publication".to_string());
        }

        Ok(Self {
            allowlist_by_uri,
            ordered_uris,
            page_size: page_size.max(1),
        })
    }

    pub fn with_page_size(mut self, page_size: usize) -> Self {
        self.page_size = page_size.max(1);
        self
    }

    pub fn uris(&self) -> &[String] {
        &self.ordered_uris
    }

    /// Dispatches one JSON-RPC 2.0 request object, returning `None` for notifications.
    pub fn dispatch_request(&self, req: &Value) -> Option<Value> {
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
        let params = obj.get("params").cloned().unwrap_or_else(|| json!({}));
        let result = match method {
            "server/discover" | "initialize" => Ok(discover_payload()),
            "ping" => Ok(json!({})),
            "skills/list" => self.handle_skills_list(&params),
            "skills/get" => self.handle_skills_get(&params),
            "resources/list" => self.handle_resources_list(&params),
            "resources/templates/list" => Ok(json!({ "resourceTemplates": [] })),
            "resources/read" => self.handle_resources_read(&params),
            _ => Err((-32601, format!("Method not found: {method}"))),
        };

        Some(match result {
            Ok(payload) => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": payload
            }),
            Err((code, message)) => rpc_error(id, code, &message),
        })
    }

    fn paginate_indices(
        &self,
        params: &Value,
    ) -> Result<(usize, usize, Option<String>), (i64, String)> {
        let start = match params.get("cursor").and_then(Value::as_str) {
            None => 0usize,
            Some(c) => c
                .parse::<usize>()
                .map_err(|_| (-32602, format!("Invalid cursor '{c}'")))?,
        };
        if start > self.ordered_uris.len() {
            return Err((-32602, "Cursor out of range".to_string()));
        }
        let end = (start + self.page_size).min(self.ordered_uris.len());
        let next_cursor = (end < self.ordered_uris.len()).then(|| end.to_string());
        Ok((start, end, next_cursor))
    }

    fn handle_skills_list(&self, params: &Value) -> Result<Value, (i64, String)> {
        let (start, end, next_cursor) = self.paginate_indices(params)?;
        let skills: Vec<Value> = self.ordered_uris[start..end]
            .iter()
            .filter_map(|uri| self.allowlist_by_uri.get(uri))
            .map(skill_list_item_json)
            .collect();
        let mut obj = Map::new();
        obj.insert("skills".to_string(), Value::Array(skills));
        if let Some(nc) = next_cursor {
            obj.insert("nextCursor".to_string(), Value::String(nc));
        }
        Ok(Value::Object(obj))
    }

    fn handle_skills_get(&self, params: &Value) -> Result<Value, (i64, String)> {
        let uri = params.get("uri").and_then(Value::as_str).ok_or_else(|| {
            (
                -32602,
                "Missing required string parameter 'uri'".to_string(),
            )
        })?;
        let Some(entry) = self.allowlist_by_uri.get(uri) else {
            return Err((-32602, format!("Unknown or unapproved skill URI: {uri}")));
        };
        Ok(json!({
            "resultType": "inline",
            "ttlMs": 300_000,
            "cacheScope": "session",
            "skill": {
                "uri": entry.uri,
                "name": entry.name,
                "version": entry.version,
                "description": entry.description,
                "manifest": entry.manifest,
                "files": [
                    {
                        "uri": entry.uri,
                        "relPath": "SKILL.md",
                        "mimeType": "text/markdown",
                        "bytes": entry.byte_len,
                        "digest": entry.digest,
                        "text": entry.raw_text
                    }
                ]
            }
        }))
    }

    fn handle_resources_list(&self, params: &Value) -> Result<Value, (i64, String)> {
        let (start, end, next_cursor) = self.paginate_indices(params)?;
        let resources: Vec<Value> = self.ordered_uris[start..end]
            .iter()
            .filter_map(|uri| self.allowlist_by_uri.get(uri))
            .map(|entry| {
                json!({
                    "uri": entry.uri,
                    "name": format!("{}/SKILL.md", entry.name),
                    "description": entry.description,
                    "mimeType": "text/markdown",
                    "size": entry.byte_len,
                    "digest": entry.digest
                })
            })
            .collect();
        let mut obj = Map::new();
        obj.insert("resources".to_string(), Value::Array(resources));
        if let Some(nc) = next_cursor {
            obj.insert("nextCursor".to_string(), Value::String(nc));
        }
        Ok(Value::Object(obj))
    }

    fn handle_resources_read(&self, params: &Value) -> Result<Value, (i64, String)> {
        let uri = params.get("uri").and_then(Value::as_str).ok_or_else(|| {
            (
                -32602,
                "Missing required string parameter 'uri'".to_string(),
            )
        })?;
        let Some(entry) = self.allowlist_by_uri.get(uri) else {
            return Err((-32602, format!("Unknown resource URI: {uri}")));
        };
        Ok(json!({
            "contents": [
                {
                    "uri": entry.uri,
                    "mimeType": "text/markdown",
                    "text": entry.raw_text
                }
            ]
        }))
    }
}

fn discover_payload() -> Value {
    json!({
        "protocolVersion": MCP_PROTOCOL_VERSION,
        "serverInfo": {
            "name": SERVER_NAME,
            "version": SERVER_VERSION
        },
        "capabilities": {
            "resources": {
                "listChanged": false
            },
            "extensions": {
                SKILLS_EXTENSION_KEY: {
                    "listChanged": false
                }
            }
        }
    })
}

fn skill_list_item_json(entry: &PublishedSkillEntry) -> Value {
    json!({
        "uri": entry.uri,
        "name": entry.name,
        "version": entry.version,
        "description": entry.description,
        "manifest": entry.manifest,
        "files": [
            {
                "uri": entry.uri,
                "relPath": "SKILL.md",
                "mimeType": "text/markdown",
                "bytes": entry.byte_len,
                "digest": entry.digest
            }
        ]
    })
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
