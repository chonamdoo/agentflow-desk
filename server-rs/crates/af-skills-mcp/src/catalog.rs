use std::collections::BTreeMap;

use af_skill_bundle::lock::verify_release_files;
use af_skill_bundle::registry::{ReviewedRelease, reviewed_releases};
use af_skill_bundle::store::SKILL_MD;
use serde_json::{Map, Value, json};

use crate::publish::load_embedded_publish_config;

/// One verified file belonging to a published immutable skill release.
#[derive(Debug, Clone)]
pub struct PublishedSkillFile {
    pub rel_path: String,
    pub uri: String,
    pub native_uri: String,
    pub mime_type: String,
    pub raw_text: String,
    pub byte_len: u64,
    pub digest: String,
}

/// Published immutable skill entry exposed over read-only MCP transports.
#[derive(Debug, Clone)]
pub struct PublishedSkillEntry {
    pub uri: String,
    pub native_uri: String,
    pub id: String,
    pub version: String,
    pub name: String,
    pub description: String,
    pub raw_text: String,
    pub byte_len: u64,
    pub digest: String,
    pub tree_digest: String,
    pub manifest: Map<String, Value>,
    pub files: Vec<PublishedSkillFile>,
}

/// Verified immutable catalog of published desk skills.
#[derive(Debug, Clone)]
pub struct SkillCatalog {
    allowlist_by_uri: BTreeMap<String, PublishedSkillEntry>,
    ordered_uris: Vec<String>,
    page_size: usize,
}

/// Paginated slice of reviewed skill entries and an optional next cursor.
pub type SkillPage<'a> = (Vec<&'a PublishedSkillEntry>, Option<String>);

/// Paginated slice of `(skill, file)` pairs and an optional next cursor.
pub type ResourcePage<'a> = (
    Vec<(&'a PublishedSkillEntry, &'a PublishedSkillFile)>,
    Option<String>,
);

/// RPC error pair `(code, message)`.
pub type RpcErr = (i64, String);

/// Builds the canonical immutable URI for one file of a reviewed desk skill release.
pub fn canonical_resource_uri(id: &str, version: &str, rel_path: &str) -> String {
    format!("skill://desk/{id}/{version}/{rel_path}")
}

/// Builds the canonical immutable URI for a reviewed desk skill release.
pub fn canonical_skill_uri(id: &str, version: &str) -> String {
    canonical_resource_uri(id, version, SKILL_MD)
}

/// Returns the MIME type for a plain-text skill file path.
pub fn text_mime_type_for(rel_path: &str) -> &'static str {
    let extension = rel_path.rsplit_once('.').map(|(_, ext)| ext);
    match extension {
        Some(ext) if ext.eq_ignore_ascii_case("md") || ext.eq_ignore_ascii_case("markdown") => {
            "text/markdown"
        }
        Some(ext) if ext.eq_ignore_ascii_case("json") => "application/json",
        _ => "text/plain",
    }
}

/// Builds the SEP-2640 native URI of one file of a release.
pub fn native_resource_uri(version: &str, name: &str, rel_path: &str) -> String {
    format!("skill://desk/releases/{version}/{name}/{rel_path}")
}

/// Builds the SEP-2640 native `SKILL.md` URI whose last skill-path segment equals the skill name.
pub fn native_skill_uri(version: &str, name: &str) -> String {
    native_resource_uri(version, name, "SKILL.md")
}

/// Resolves a list cursor into `(start, end, next_cursor)` bounds over `len` items.
pub fn page_bounds(
    len: usize,
    page_size: usize,
    cursor: Option<&str>,
) -> Result<(usize, usize, Option<String>), RpcErr> {
    let start = match cursor {
        None => 0usize,
        Some(c) => c
            .parse::<usize>()
            .map_err(|_| (-32602, format!("Invalid cursor '{c}'")))?,
    };
    if start > len {
        return Err((-32602, "Cursor out of range".to_string()));
    }
    let end = start.saturating_add(page_size).min(len);
    Ok((start, end, (end < len).then(|| end.to_string())))
}

fn build_published_files(
    found: &ReviewedRelease,
    parsed_name: &str,
) -> Result<Vec<PublishedSkillFile>, String> {
    let bytes_by_path: BTreeMap<&str, &'static [u8]> = found.files.iter().copied().collect();
    let ordered_locked = found
        .release
        .files
        .iter()
        .filter(|f| f.rel_path == SKILL_MD)
        .chain(
            found
                .release
                .files
                .iter()
                .filter(|f| f.rel_path != SKILL_MD),
        );
    let mut files = Vec::with_capacity(found.release.files.len());
    for locked in ordered_locked {
        let raw = bytes_by_path.get(locked.rel_path.as_str()).ok_or_else(|| {
            format!(
                "Embedded file '{}' missing for {}@{}",
                locked.rel_path, found.id, found.release.version
            )
        })?;
        let file_text = std::str::from_utf8(raw)
            .map_err(|e| format!("File '{}' UTF-8 error: {e}", locked.rel_path))?
            .to_string();
        files.push(PublishedSkillFile {
            rel_path: locked.rel_path.clone(),
            uri: canonical_resource_uri(&found.id, &found.release.version, &locked.rel_path),
            native_uri: native_resource_uri(&found.release.version, parsed_name, &locked.rel_path),
            mime_type: text_mime_type_for(&locked.rel_path).to_string(),
            raw_text: file_text,
            byte_len: locked.bytes,
            digest: format!("sha256:{}", locked.sha256),
        });
    }
    Ok(files)
}

fn published_file_json(file: &PublishedSkillFile, include_text: bool) -> Value {
    let mut obj = Map::new();
    obj.insert("uri".to_string(), json!(file.uri));
    obj.insert("relPath".to_string(), json!(file.rel_path));
    obj.insert("mimeType".to_string(), json!(file.mime_type));
    obj.insert("bytes".to_string(), json!(file.byte_len));
    obj.insert("digest".to_string(), json!(file.digest));
    if include_text {
        obj.insert("text".to_string(), json!(file.raw_text));
    }
    Value::Object(obj)
}

impl SkillCatalog {
    /// Builds a verified catalog from the embedded reviewed registry and publish config.
    pub fn from_embedded(only_id: Option<&str>) -> Result<Self, String> {
        let releases = reviewed_releases().map_err(|e| e.to_string())?;
        let publish_specs = load_embedded_publish_config()?;
        Self::from_releases(releases, &publish_specs, only_id, 50)
    }

    /// Builds a verified catalog from caller-supplied reviewed releases and publish specs.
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
            let parsed = verify_release_files(&found.id, &found.release, &found.files)
                .map_err(|e| format!("Embedded release failed verification: {e}"))?;
            let files = build_published_files(found, &parsed.name)?;
            let skill_md = files
                .first()
                .ok_or_else(|| format!("Locked SKILL.md missing for {pub_id}@{pub_ver}"))?;
            let uri = skill_md.uri.clone();
            let entry = PublishedSkillEntry {
                uri: uri.clone(),
                native_uri: skill_md.native_uri.clone(),
                id: found.id.clone(),
                version: found.release.version.clone(),
                name: parsed.name.clone(),
                description: parsed.description.clone(),
                raw_text: skill_md.raw_text.clone(),
                byte_len: skill_md.byte_len,
                digest: skill_md.digest.clone(),
                tree_digest: format!("sha256:{}", found.release.tree.sha256),
                manifest: parsed.raw_frontmatter,
                files,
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

    /// Builds a catalog from already verified entries; an empty catalog is allowed.
    pub fn from_entries(entries: Vec<PublishedSkillEntry>, page_size: usize) -> Self {
        let mut allowlist_by_uri = BTreeMap::new();
        let mut ordered_uris = Vec::new();
        for entry in entries {
            let uri = entry.uri.clone();
            if allowlist_by_uri.insert(uri.clone(), entry).is_none() {
                ordered_uris.push(uri);
            }
        }
        Self {
            allowlist_by_uri,
            ordered_uris,
            page_size: page_size.max(1),
        }
    }

    /// Sets pagination page size (minimum 1).
    pub fn with_page_size(mut self, page_size: usize) -> Self {
        self.page_size = page_size.max(1);
        self
    }

    /// Returns ordered canonical URIs in the catalog.
    pub fn uris(&self) -> &[String] {
        &self.ordered_uris
    }

    /// Returns all published entries in deterministic catalog order.
    pub fn entries(&self) -> Vec<&PublishedSkillEntry> {
        self.ordered_uris
            .iter()
            .filter_map(|uri| self.allowlist_by_uri.get(uri))
            .collect()
    }

    /// Returns one page of entries and an optional next cursor.
    pub fn paginate(&self, cursor: Option<&str>) -> Result<SkillPage<'_>, RpcErr> {
        let (start, end, next_cursor) =
            page_bounds(self.ordered_uris.len(), self.page_size, cursor)?;
        let entries = self.ordered_uris[start..end]
            .iter()
            .filter_map(|uri| self.allowlist_by_uri.get(uri))
            .collect();
        Ok((entries, next_cursor))
    }

    /// Returns one page of all locked files across published skills (`SKILL.md` first per skill).
    pub fn paginate_resources(&self, cursor: Option<&str>) -> Result<ResourcePage<'_>, RpcErr> {
        let all: Vec<(&PublishedSkillEntry, &PublishedSkillFile)> = self
            .ordered_uris
            .iter()
            .filter_map(|uri| self.allowlist_by_uri.get(uri))
            .flat_map(|entry| entry.files.iter().map(move |file| (entry, file)))
            .collect();
        let (start, end, next_cursor) = page_bounds(all.len(), self.page_size, cursor)?;
        Ok((all[start..end].to_vec(), next_cursor))
    }

    /// Looks up a skill strictly by its exact canonical URI.
    pub fn get_by_uri(&self, uri: &str) -> Option<&PublishedSkillEntry> {
        self.allowlist_by_uri.get(uri)
    }

    /// Looks up any locked file strictly by its exact canonical URI.
    pub fn get_file_by_uri(&self, uri: &str) -> Option<&PublishedSkillFile> {
        self.allowlist_by_uri
            .values()
            .flat_map(|entry| entry.files.iter())
            .find(|file| file.uri == uri)
    }

    /// Looks up a skill strictly by its exact native SEP-2640 URI.
    pub fn get_by_native_uri(&self, uri: &str) -> Option<&PublishedSkillEntry> {
        self.allowlist_by_uri
            .values()
            .find(|entry| entry.native_uri == uri)
    }

    /// Looks up any locked file strictly by its exact native SEP-2640 URI.
    pub fn get_file_by_native_uri(&self, uri: &str) -> Option<&PublishedSkillFile> {
        self.allowlist_by_uri
            .values()
            .flat_map(|entry| entry.files.iter())
            .find(|file| file.native_uri == uri)
    }

    /// Looks up a skill by ID and optional version, failing closed on missing or ambiguous matches.
    pub fn get_by_id(
        &self,
        id: &str,
        version: Option<&str>,
    ) -> Result<&PublishedSkillEntry, (i64, String)> {
        if let Some(ver) = version {
            let uri = canonical_skill_uri(id, ver);
            return self.get_by_uri(&uri).ok_or_else(|| {
                let message =
                    af_skill_bundle::withdrawn_skills::format_withdrawn_skill_error("Skill", id)
                        .unwrap_or_else(|| format!("Unknown skill {id}@{ver}"));
                (-32602, message)
            });
        }

        let matches: Vec<&PublishedSkillEntry> = self
            .ordered_uris
            .iter()
            .filter_map(|uri| self.allowlist_by_uri.get(uri))
            .filter(|entry| entry.id == id)
            .collect();

        match matches.as_slice() {
            [single] => Ok(*single),
            [] => {
                let message =
                    af_skill_bundle::withdrawn_skills::format_withdrawn_skill_error("Skill", id)
                        .unwrap_or_else(|| format!("Unknown skill id: {id}"));
                Err((-32602, message))
            }
            _ => Err((
                -32602,
                format!("Ambiguous skill id '{id}'; specify version"),
            )),
        }
    }
}

pub(crate) fn withdrawn_error_for_uri(uri: &str) -> Option<String> {
    let rest = uri.strip_prefix("skill://desk/")?;
    let skill_id = if let Some(after_releases) = rest.strip_prefix("releases/") {
        let mut parts = after_releases.split('/');
        let _version = parts.next()?;
        parts.next()?
    } else {
        rest.split('/').next()?
    };
    af_skill_bundle::withdrawn_skills::format_withdrawn_skill_error("Skill", skill_id)
}

/// Parses an optional JSON-RPC `cursor` string field, failing closed on non-string values.
pub fn parse_optional_cursor(params: &Value) -> Result<Option<&str>, RpcErr> {
    match params.get("cursor") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(c)) => Ok(Some(c.as_str())),
        Some(_) => Err((-32602, "Parameter 'cursor' must be a string".to_string())),
    }
}

fn tool_manifest(entry: &PublishedSkillEntry) -> Value {
    let metadata = entry.manifest.get("metadata").and_then(Value::as_object);
    let field = |key: &str| metadata?.get(key)?.as_str();
    json!({
        "name": entry.name,
        "description": entry.description,
        "license": entry.manifest.get("license").and_then(Value::as_str),
        "metadata": {
            "version": field("version"),
            "author": field("author"),
            "origin": field("origin")
        }
    })
}

/// Renders the shared progressive-disclosure summary object for one skill.
pub fn skill_summary_json(entry: &PublishedSkillEntry) -> Value {
    let files: Vec<Value> = entry
        .files
        .iter()
        .map(|file| published_file_json(file, false))
        .collect();
    json!({
        "uri": entry.uri,
        "id": entry.id,
        "name": entry.name,
        "version": entry.version,
        "description": entry.description,
        "manifest": tool_manifest(entry),
        "files": files
    })
}

/// Renders the shared inline verified payload for one skill.
pub fn skill_inline_payload_json(entry: &PublishedSkillEntry) -> Value {
    let files: Vec<Value> = entry
        .files
        .iter()
        .map(|file| published_file_json(file, true))
        .collect();
    json!({
        "resultType": "inline",
        "ttlMs": 300_000,
        "cacheScope": "session",
        "skill": {
            "uri": entry.uri,
            "id": entry.id,
            "name": entry.name,
            "version": entry.version,
            "description": entry.description,
            "manifest": tool_manifest(entry),
            "files": files
        }
    })
}
