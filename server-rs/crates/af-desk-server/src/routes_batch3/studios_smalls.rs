use std::collections::{BTreeMap, HashMap, HashSet};

use af_desk_db::write::{new_uuid, now_iso, sha256_lower_hex};
use bytes::Bytes;
use chrono::DateTime;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};
use subtle::ConstantTimeEq;

use crate::chat_attachments::{decode_base64_relaxed, encode_base64};
use crate::routes_batch3::Batch3Context;
use crate::routes_batch3::studios_workbench_factory::{ensure_studios_loaded, persist_studios};
use crate::routes_wave0::json_response_opts;
use crate::tool_approvals::is_desktop_owner_actor;

const MAX_BACKUP_FILES: usize = 2048;
const MAX_BACKUP_FILE_BYTES: usize = 20 * 1024 * 1024;
const MAX_BACKUP_TOTAL_BYTES: usize = 64 * 1024 * 1024;
const CATALOG_FILENAME: &str = "catalog.json";
const BACKUP_RECIPES_FILENAME: &str = "bot-recipes.json";
const ALLOWED_CATEGORIES: &[&str] = &[
    "youtube",
    "newsletter",
    "social",
    "podcast",
    "blog",
    "commerce",
    "education",
    "custom",
];
const ALLOWED_PLATFORMS: &[&str] = &[
    "youtube_shorts",
    "youtube_longform",
    "instagram",
    "threads",
    "tiktok",
    "naver_blog",
    "x",
    "telegram",
    "slack",
    "web",
    "custom",
];
const BOT_COMMAND_VERBS: &[&str] = &["recipes", "create", "run", "status", "vault", "approve"];

/// Handles `POST /studios/backup/verify` and `POST /studios/bot/command`.
pub fn handle(
    method: &Method,
    path: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    if *method == Method::POST && path == "/studios/backup/verify" {
        return Some(handle_backup_verify(ctx));
    }
    if *method == Method::POST && path == "/studios/bot/command" {
        return Some(handle_bot_command(ctx));
    }
    None
}

fn b3_ok(ctx: &Batch3Context<'_>, status: StatusCode, payload: &Value) -> Response<Full<Bytes>> {
    json_response_opts(status, payload, ctx.csp_host, ctx.skip_csp)
}

fn bad_cmd(ctx: &Batch3Context<'_>, msg: &str) -> Response<Full<Bytes>> {
    ctx.err(StatusCode::BAD_REQUEST, "invalid_bot_command", msg)
}

fn is_lower_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn safe_hex_equal(a: &str, b: &str) -> bool {
    if a.len() != b.len() {
        return false;
    }
    bool::from(a.as_bytes().ct_eq(b.as_bytes()))
}

fn is_valid_studio_id(id: &str) -> bool {
    if id.is_empty() || id.len() > 64 || matches!(id, "recipes" | "vault" | "bot") {
        return false;
    }
    let mut bytes = id.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    matches!(first, b'a'..=b'z' | b'0'..=b'9')
        && bytes.all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-'))
}

fn is_safe_backup_relative_path(raw: &str) -> bool {
    if raw.is_empty()
        || raw.len() > 260
        || raw.starts_with('/')
        || raw.ends_with('/')
        || raw.contains('\\')
        || raw.contains("//")
        || raw.chars().any(|c| c.is_control())
    {
        return false;
    }
    raw.split('/')
        .all(|seg| !seg.is_empty() && seg != "." && seg != ".." && !seg.contains(".."))
}

fn push_verify_error(
    errors: &mut Vec<Value>,
    code: &str,
    relative_path: Option<&str>,
    message: String,
) {
    let mut obj = serde_json::Map::new();
    obj.insert("code".to_string(), Value::String(code.to_string()));
    if let Some(rel) = relative_path {
        obj.insert("relativePath".to_string(), Value::String(rel.to_string()));
    }
    obj.insert("message".to_string(), Value::String(message));
    errors.push(Value::Object(obj));
}

fn invalid_schema_response(ctx: &Batch3Context<'_>, message: &str) -> Response<Full<Bytes>> {
    let mut errors = Vec::new();
    push_verify_error(&mut errors, "invalid_schema", None, message.to_string());
    b3_ok(
        ctx,
        StatusCode::UNPROCESSABLE_ENTITY,
        &json!({
            "verification": {
                "valid": false,
                "errors": errors,
                "verifiedFileCount": 0,
                "totalBytes": 0,
                "manifestSha256": Value::Null,
            }
        }),
    )
}

fn compute_backup_manifest_sha256(scope_studio_id: &Value, files: &[&Value]) -> Option<String> {
    let canonical_files: Vec<Value> = files
        .iter()
        .filter_map(|entry| {
            Some(json!({
                "relativePath": entry.get("relativePath")?,
                "sizeBytes": entry.get("sizeBytes")?,
                "sha256": entry.get("sha256")?,
            }))
        })
        .collect();
    if canonical_files.len() != files.len() {
        return None;
    }
    let canonical = json!({
        "schema": 1,
        "kind": "agentflow.studio.backup_manifest",
        "scopeStudioId": scope_studio_id,
        "files": canonical_files,
    });
    let serialized = serde_json::to_string(&canonical).ok()?;
    Some(sha256_lower_hex(serialized.as_bytes()))
}

fn handle_backup_verify(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    let raw = match ctx.parse_json() {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let Some(obj) = raw.as_object() else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "bad_request",
            "Request body must be a JSON object",
        );
    };
    for key in obj.keys() {
        if !matches!(
            key.as_str(),
            "schema"
                | "kind"
                | "scopeStudioId"
                | "createdAt"
                | "fileCount"
                | "totalBytes"
                | "files"
                | "manifestSha256"
        ) {
            return invalid_schema_response(ctx, &format!("Unexpected field: {key}"));
        }
    }
    if obj.get("schema").and_then(Value::as_u64) != Some(1) {
        return invalid_schema_response(ctx, "schema must be 1");
    }
    if obj.get("kind").and_then(Value::as_str) != Some("agentflow.studio.backup_manifest") {
        return invalid_schema_response(ctx, "kind must be agentflow.studio.backup_manifest");
    }
    let scope_studio_val = match obj.get("scopeStudioId") {
        Some(Value::Null) => Value::Null,
        Some(Value::String(s)) if is_valid_studio_id(s) => Value::String(s.clone()),
        _ => {
            return invalid_schema_response(ctx, "scopeStudioId must be null or a valid studio id");
        }
    };
    let scope_studio_id = scope_studio_val.as_str();
    let Some(created_at) = obj.get("createdAt").and_then(Value::as_str) else {
        return invalid_schema_response(ctx, "createdAt must be an ISO-8601 string");
    };
    if DateTime::parse_from_rfc3339(created_at).is_err() {
        return invalid_schema_response(ctx, "createdAt must be valid RFC3339 datetime");
    }
    let Some(declared_file_count) = obj.get("fileCount").and_then(Value::as_u64) else {
        return invalid_schema_response(ctx, "fileCount must be an integer");
    };
    if declared_file_count > MAX_BACKUP_FILES as u64 {
        return invalid_schema_response(ctx, "fileCount exceeds limit");
    }
    let Some(declared_total_bytes) = obj.get("totalBytes").and_then(Value::as_u64) else {
        return invalid_schema_response(ctx, "totalBytes must be an integer");
    };
    if declared_total_bytes > MAX_BACKUP_TOTAL_BYTES as u64 {
        return invalid_schema_response(ctx, "totalBytes exceeds limit");
    }
    let Some(files_arr) = obj.get("files").and_then(Value::as_array) else {
        return invalid_schema_response(ctx, "files must be an array");
    };
    if files_arr.len() > MAX_BACKUP_FILES {
        return invalid_schema_response(ctx, "files array exceeds maximum entry count");
    }
    let Some(manifest_sha) = obj.get("manifestSha256").and_then(Value::as_str) else {
        return invalid_schema_response(ctx, "manifestSha256 is required");
    };
    if !is_lower_sha256_hex(manifest_sha) {
        return invalid_schema_response(ctx, "manifestSha256 must be 64 lowercase hex characters");
    }

    let mut file_refs = Vec::with_capacity(files_arr.len());
    for entry in files_arr {
        let Some(fobj) = entry.as_object() else {
            return invalid_schema_response(ctx, "Each file entry must be an object");
        };
        for key in fobj.keys() {
            if !matches!(
                key.as_str(),
                "relativePath" | "sizeBytes" | "sha256" | "contentBase64"
            ) {
                return invalid_schema_response(ctx, &format!("Unexpected file field: {key}"));
            }
        }
        let Some(rel) = fobj.get("relativePath").and_then(Value::as_str) else {
            return invalid_schema_response(ctx, "File entry missing relativePath");
        };
        if rel.is_empty() || rel.len() > 260 {
            return invalid_schema_response(ctx, "File relativePath length invalid");
        }
        let Some(size_bytes) = fobj.get("sizeBytes").and_then(Value::as_u64) else {
            return invalid_schema_response(ctx, "File entry missing sizeBytes");
        };
        if size_bytes > MAX_BACKUP_FILE_BYTES as u64 {
            return invalid_schema_response(ctx, "File entry sizeBytes exceeds maximum");
        }
        let Some(sha) = fobj.get("sha256").and_then(Value::as_str) else {
            return invalid_schema_response(ctx, "File entry missing sha256");
        };
        if !is_lower_sha256_hex(sha) {
            return invalid_schema_response(ctx, "File entry sha256 must be 64 hex chars");
        }
        if fobj.get("contentBase64").and_then(Value::as_str).is_none() {
            return invalid_schema_response(ctx, "File entry missing contentBase64");
        }
        file_refs.push(entry);
    }

    let mut errors = Vec::new();
    if declared_file_count as usize != files_arr.len() {
        push_verify_error(
            &mut errors,
            "count_mismatch",
            None,
            format!(
                "Manifest fileCount ({declared_file_count}) does not match files length ({})",
                files_arr.len()
            ),
        );
    }

    let mut seen_paths = HashSet::new();
    let mut verified_bytes: BTreeMap<String, (Vec<u8>, String)> = BTreeMap::new();
    let mut computed_total_bytes: u64 = 0;
    let mut verified_file_count: usize = 0;
    let mut previous_path: Option<String> = None;

    for entry in files_arr {
        let rel = entry["relativePath"].as_str().unwrap_or("");
        let declared_size = entry["sizeBytes"].as_u64().unwrap_or(0);
        let declared_sha = entry["sha256"].as_str().unwrap_or("");
        let b64 = entry["contentBase64"].as_str().unwrap_or("");

        computed_total_bytes = computed_total_bytes.saturating_add(declared_size);

        if !is_safe_backup_relative_path(rel) {
            push_verify_error(
                &mut errors,
                "path_escape",
                Some(rel),
                format!("Forbidden relativePath in backup manifest: {rel}"),
            );
            continue;
        }
        if let Some(scope_id) = scope_studio_id {
            let scoped_prefix = format!("{scope_id}/");
            if rel != CATALOG_FILENAME
                && rel != BACKUP_RECIPES_FILENAME
                && !rel.starts_with(&scoped_prefix)
            {
                push_verify_error(
                    &mut errors,
                    "scope_violation",
                    Some(rel),
                    format!("File {rel} escapes scoped studio {scope_id}"),
                );
            }
        }
        if !seen_paths.insert(rel.to_string()) {
            push_verify_error(
                &mut errors,
                "duplicate_path",
                Some(rel),
                format!("Duplicate manifest entry: {rel}"),
            );
        }
        if let Some(prev) = previous_path.as_deref()
            && prev >= rel
        {
            push_verify_error(
                &mut errors,
                "unsorted_manifest",
                Some(rel),
                "Manifest entries must be strictly sorted by relativePath".to_string(),
            );
        }
        previous_path = Some(rel.to_string());

        let decoded_opt = if b64.is_empty() {
            Some(Vec::new())
        } else if b64.len() > MAX_BACKUP_FILE_BYTES * 2 {
            None
        } else {
            decode_base64_relaxed(b64)
        };
        let Some(decoded) = decoded_opt else {
            push_verify_error(
                &mut errors,
                "invalid_base64",
                Some(rel),
                format!("File {rel} has invalid base64 content"),
            );
            continue;
        };
        if decoded.len() as u64 != declared_size {
            push_verify_error(
                &mut errors,
                "size_mismatch",
                Some(rel),
                format!(
                    "File {rel} decoded byte length ({}) does not match declared sizeBytes ({declared_size})",
                    decoded.len()
                ),
            );
            continue;
        }
        let actual_sha = sha256_lower_hex(&decoded);
        if !safe_hex_equal(&actual_sha, declared_sha) {
            push_verify_error(
                &mut errors,
                "file_sha256_mismatch",
                Some(rel),
                format!("File {rel} failed SHA-256 integrity check"),
            );
            continue;
        }
        verified_file_count += 1;
        verified_bytes.insert(rel.to_string(), (decoded, actual_sha));
    }

    if computed_total_bytes != declared_total_bytes
        || computed_total_bytes > MAX_BACKUP_TOTAL_BYTES as u64
    {
        push_verify_error(
            &mut errors,
            "total_bytes_mismatch",
            None,
            format!(
                "Manifest totalBytes ({declared_total_bytes}) does not match sum of file sizes ({computed_total_bytes})"
            ),
        );
    }

    let expected_manifest_sha = compute_backup_manifest_sha256(&scope_studio_val, &file_refs);
    if !expected_manifest_sha
        .as_deref()
        .is_some_and(|exp| safe_hex_equal(manifest_sha, exp))
    {
        push_verify_error(
            &mut errors,
            "manifest_sha256_mismatch",
            None,
            "Backup manifest root SHA-256 digest mismatch".to_string(),
        );
    }

    verify_backup_catalog_and_references(&verified_bytes, &mut errors);

    let valid = errors.is_empty();
    let status = if valid {
        StatusCode::OK
    } else {
        StatusCode::UNPROCESSABLE_ENTITY
    };
    b3_ok(
        ctx,
        status,
        &json!({
            "verification": {
                "valid": valid,
                "errors": errors,
                "verifiedFileCount": verified_file_count,
                "totalBytes": computed_total_bytes,
                "manifestSha256": expected_manifest_sha,
            }
        }),
    )
}

fn verify_backup_catalog_and_references(
    verified_bytes: &BTreeMap<String, (Vec<u8>, String)>,
    errors: &mut Vec<Value>,
) {
    let Some((catalog_bytes, _)) = verified_bytes.get(CATALOG_FILENAME) else {
        push_verify_error(
            errors,
            "missing_catalog",
            Some(CATALOG_FILENAME),
            "Backup manifest must include a verified catalog.json".to_string(),
        );
        return;
    };
    let Ok(catalog) = serde_json::from_slice::<Value>(catalog_bytes) else {
        push_verify_error(
            errors,
            "invalid_catalog",
            Some(CATALOG_FILENAME),
            "Backup catalog.json is not valid JSON".to_string(),
        );
        return;
    };
    let Some(cat_obj) = catalog.as_object() else {
        push_verify_error(
            errors,
            "invalid_catalog",
            Some(CATALOG_FILENAME),
            "Backup catalog.json must be an object".to_string(),
        );
        return;
    };
    let valid_shape = cat_obj.get("schema").and_then(Value::as_u64) == Some(1)
        && cat_obj.get("studios").and_then(Value::as_array).is_some()
        && cat_obj.get("sessions").and_then(Value::as_array).is_some()
        && cat_obj
            .get("deliverables")
            .and_then(Value::as_array)
            .is_some()
        && cat_obj.get("evidence").and_then(Value::as_array).is_some();
    if !valid_shape {
        push_verify_error(
            errors,
            "invalid_catalog",
            Some(CATALOG_FILENAME),
            "Backup catalog.json failed schema validation".to_string(),
        );
        return;
    }

    let studios = cat_obj["studios"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let sessions = cat_obj["sessions"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let deliverables = cat_obj["deliverables"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let evidence = cat_obj["evidence"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);

    let studio_ids: HashSet<&str> = studios
        .iter()
        .filter_map(|s| s.get("id").and_then(Value::as_str))
        .collect();
    let mut sessions_by_studio: HashMap<&str, HashSet<&str>> = HashMap::new();
    for s in sessions {
        let sid = s.get("studioId").and_then(Value::as_str).unwrap_or("");
        let id = s.get("id").and_then(Value::as_str).unwrap_or("");
        if !studio_ids.contains(sid) || id.is_empty() {
            push_verify_error(
                errors,
                "invalid_catalog",
                Some(CATALOG_FILENAME),
                format!("Session {id} references unknown studio {sid}"),
            );
            continue;
        }
        sessions_by_studio.entry(sid).or_default().insert(id);
    }

    let mut referenced_paths = HashSet::new();
    referenced_paths.insert(CATALOG_FILENAME.to_string());
    if verified_bytes.contains_key(BACKUP_RECIPES_FILENAME) {
        referenced_paths.insert(BACKUP_RECIPES_FILENAME.to_string());
    }

    for d in deliverables {
        let did = d.get("id").and_then(Value::as_str).unwrap_or("");
        let sid = d.get("studioId").and_then(Value::as_str).unwrap_or("");
        let sess_id = d.get("sessionId").and_then(Value::as_str);
        let storage_key = d.get("storageKey").and_then(Value::as_str).unwrap_or("");
        let sha = d.get("sha256").and_then(Value::as_str).unwrap_or("");
        if !studio_ids.contains(sid) {
            push_verify_error(
                errors,
                "invalid_catalog",
                Some(CATALOG_FILENAME),
                format!("Deliverable {did} references unknown studio {sid}"),
            );
        } else if let Some(ssid) = sess_id
            && !sessions_by_studio
                .get(sid)
                .is_some_and(|set| set.contains(ssid))
        {
            push_verify_error(
                errors,
                "invalid_catalog",
                Some(CATALOG_FILENAME),
                format!("Deliverable {did} references unknown session {ssid}"),
            );
        }
        let rel = format!("{sid}/artifacts/{storage_key}");
        referenced_paths.insert(rel.clone());
        match verified_bytes.get(&rel) {
            None => push_verify_error(
                errors,
                "missing_referenced_file",
                Some(&rel),
                format!("Referenced deliverable missing from backup: {rel}"),
            ),
            Some((_, actual_sha)) if !safe_hex_equal(actual_sha, sha) => push_verify_error(
                errors,
                "referenced_file_sha256_mismatch",
                Some(&rel),
                format!("Deliverable {rel} SHA-256 does not match catalog record"),
            ),
            _ => {}
        }
    }

    for ev in evidence {
        let eid = ev.get("id").and_then(Value::as_str).unwrap_or("");
        let sid = ev.get("studioId").and_then(Value::as_str).unwrap_or("");
        let sess_id = ev.get("sessionId").and_then(Value::as_str).unwrap_or("");
        let storage_key = ev.get("storageKey").and_then(Value::as_str).unwrap_or("");
        let sha = ev.get("sha256").and_then(Value::as_str).unwrap_or("");
        if !studio_ids.contains(sid)
            || !sessions_by_studio
                .get(sid)
                .is_some_and(|set| set.contains(sess_id))
        {
            push_verify_error(
                errors,
                "invalid_catalog",
                Some(CATALOG_FILENAME),
                format!("Visual evidence {eid} references unknown studio or session"),
            );
        }
        let rel = format!("{sid}/evidence/{storage_key}");
        referenced_paths.insert(rel.clone());
        match verified_bytes.get(&rel) {
            None => push_verify_error(
                errors,
                "missing_referenced_file",
                Some(&rel),
                format!("Referenced visual evidence missing from backup: {rel}"),
            ),
            Some((_, actual_sha)) if !safe_hex_equal(actual_sha, sha) => push_verify_error(
                errors,
                "referenced_file_sha256_mismatch",
                Some(&rel),
                format!("Visual evidence {rel} SHA-256 does not match catalog record"),
            ),
            _ => {}
        }
    }

    if let Some((recipes_bytes, _)) = verified_bytes.get(BACKUP_RECIPES_FILENAME) {
        let valid_recipes = serde_json::from_slice::<Value>(recipes_bytes)
            .ok()
            .is_some_and(|val| {
                val.get("schema").and_then(Value::as_u64) == Some(1)
                    && val
                        .get("recipes")
                        .and_then(Value::as_array)
                        .is_some_and(|arr| {
                            arr.iter().all(|r| {
                                r.get("id")
                                    .and_then(Value::as_str)
                                    .is_some_and(is_valid_studio_id)
                                    && r.get("name")
                                        .and_then(Value::as_str)
                                        .is_some_and(|s| !s.is_empty())
                                    && r.get("artifactTemplates")
                                        .and_then(Value::as_array)
                                        .is_some_and(|t| !t.is_empty() && t.len() <= 16)
                            })
                        })
            });
        if !valid_recipes {
            push_verify_error(
                errors,
                "invalid_recipes",
                Some(BACKUP_RECIPES_FILENAME),
                "Backup bot-recipes.json failed schema validation".to_string(),
            );
        }
    }

    for rel in verified_bytes.keys() {
        if !referenced_paths.contains(rel) {
            push_verify_error(
                errors,
                "unreferenced_file",
                Some(rel),
                format!("Backup contains unreferenced file: {rel}"),
            );
        }
    }
}

struct ParsedBotCommand {
    verb: String,
    mutating: bool,
    args: Vec<String>,
    flags: HashMap<String, String>,
}

fn contains_plaintext_secret(text: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "sk-ant-", "sk-proj-", "ghp_", "gho_", "xoxb-", "xoxp-", "AIza",
    ];
    PREFIXES.iter().any(|p| text.contains(p))
}

fn tokenize_bot_command(raw: &str) -> Result<Vec<String>, String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    for ch in raw.chars() {
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            } else {
                current.push(ch);
            }
            continue;
        }
        if ch == '"' || ch == '\'' {
            quote = Some(ch);
            continue;
        }
        if ch.is_whitespace() {
            if !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
            continue;
        }
        current.push(ch);
    }
    if quote.is_some() {
        return Err("Unterminated quote in bot command".to_string());
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    Ok(tokens)
}

fn parse_bot_command(raw: &str) -> Result<ParsedBotCommand, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_control()) {
        return Err("Bot command is empty or contains forbidden characters".to_string());
    }
    let tokens = tokenize_bot_command(trimmed)?;
    if tokens.first().map(String::as_str) != Some("/bot") {
        return Err("Bot command must start with /bot".to_string());
    }
    let Some(verb) = tokens.get(1).cloned() else {
        return Err("Unsupported bot command verb: (missing)".to_string());
    };
    if !BOT_COMMAND_VERBS.contains(&verb.as_str()) {
        return Err(format!("Unsupported bot command verb: {verb}"));
    }
    let mut args = Vec::new();
    let mut flags = HashMap::new();
    let mut idx = 2;
    while idx < tokens.len() {
        let tok = &tokens[idx];
        if let Some(flag_body) = tok.strip_prefix("--") {
            let (key, val) = if let Some((k, v)) = flag_body.split_once('=') {
                (k.to_string(), v.to_string())
            } else {
                let next_val = tokens.get(idx + 1).cloned().unwrap_or_default();
                idx += 1;
                (flag_body.to_string(), next_val)
            };
            if !matches!(key.as_str(), "locales" | "platforms" | "recipe") || val.trim().is_empty()
            {
                return Err(format!("Invalid or unsupported bot command flag: --{key}"));
            }
            flags.insert(key, val.trim().to_string());
        } else {
            args.push(tok.clone());
        }
        idx += 1;
    }
    let mutating = matches!(verb.as_str(), "create" | "run" | "approve");
    Ok(ParsedBotCommand {
        verb,
        mutating,
        args,
        flags,
    })
}

fn default_builtin_recipes() -> Vec<Value> {
    vec![
        json!({
            "recipeId": "youtube-shorts-factory",
            "id": "youtube-shorts-factory",
            "name": "YouTube Shorts Daily Factory",
            "category": "youtube",
            "description": "Scout trends, draft short-form scripts, and produce review-gated upload packages.",
            "targetPlatforms": ["youtube_shorts", "instagram", "tiktok"],
            "locales": ["ko", "en"],
            "pipelineStages": ["스카우트", "대본 초안", "검수", "게시 승인"],
            "artifactTemplates": []
        }),
        json!({
            "recipeId": "research-digest-studio",
            "id": "research-digest-studio",
            "name": "Research & Newsletter Digest",
            "category": "newsletter",
            "description": "Synthesize primary sources into verified weekly briefing editions.",
            "targetPlatforms": ["naver_blog", "web", "x"],
            "locales": ["ko"],
            "pipelineStages": ["수집", "초안 작성", "근거 검수", "발행 승인"],
            "artifactTemplates": []
        }),
    ]
}

fn load_merged_recipes(ctx: &Batch3Context<'_>) -> Vec<Value> {
    let mut by_id: BTreeMap<String, Value> = BTreeMap::new();
    for r in default_builtin_recipes() {
        if let Some(id) = r.get("recipeId").and_then(Value::as_str) {
            by_id.insert(id.to_string(), r);
        }
    }
    if let Ok(guard) = ctx.state.recipes.lock() {
        for (k, v) in guard.iter() {
            by_id.insert(k.clone(), v.clone());
        }
    }
    by_id.into_values().collect()
}

fn find_recipe(ctx: &Batch3Context<'_>, recipe_id: &str) -> Option<Value> {
    if let Ok(guard) = ctx.state.recipes.lock()
        && let Some(found) = guard.get(recipe_id)
    {
        return Some(found.clone());
    }
    default_builtin_recipes().into_iter().find(|r| {
        r.get("recipeId").and_then(Value::as_str) == Some(recipe_id)
            || r.get("id").and_then(Value::as_str) == Some(recipe_id)
    })
}

fn is_human_approval_actor(actor: &str) -> bool {
    let trimmed = actor.trim();
    if trimmed.is_empty() || trimmed.starts_with("bot:") || trimmed == "bot" {
        return false;
    }
    is_desktop_owner_actor(trimmed)
        || trimmed.starts_with("mobile:standard")
        || matches!(trimmed, "owner" | "owner-human" | "local-human")
}

fn handle_bot_command(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    ensure_studios_loaded(ctx);
    let body = match ctx.parse_json() {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let Some(obj) = body.as_object() else {
        return bad_cmd(ctx, "Request body must be a JSON object");
    };
    for key in obj.keys() {
        if !matches!(
            key.as_str(),
            "command" | "confirmedHuman" | "expectedSha256" | "note"
        ) {
            return bad_cmd(ctx, &format!("Unknown field: {key}"));
        }
    }
    let Some(raw_command) = obj.get("command").and_then(Value::as_str) else {
        return bad_cmd(ctx, "command string is required");
    };
    if raw_command.len() > 2000 {
        return bad_cmd(ctx, "command exceeds maximum length");
    }
    let note = match obj.get("note") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if !s.trim().is_empty() && s.len() <= 500 => {
            Some(s.trim().to_string())
        }
        _ => {
            return bad_cmd(ctx, "note must be a 1..500 character string");
        }
    };
    if contains_plaintext_secret(raw_command)
        || note.as_deref().is_some_and(contains_plaintext_secret)
    {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "plaintext_secret_forbidden",
            "Plaintext secrets must never appear in bot commands",
        );
    }

    let parsed = match parse_bot_command(raw_command) {
        Ok(p) => p,
        Err(msg) => return bad_cmd(ctx, &msg),
    };

    if parsed.mutating && ctx.actor == "mobile:readonly" {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "mobile_scope_denied",
            &format!(
                "Read-only mobile session cannot execute mutating bot command: /bot {}",
                parsed.verb
            ),
        );
    }

    match parsed.verb.as_str() {
        "recipes" => handle_bot_recipes(ctx, &parsed),
        "create" => handle_bot_create(ctx, &parsed),
        "run" => handle_bot_run(ctx, &parsed),
        "status" => handle_bot_status(ctx, &parsed),
        "vault" => handle_bot_vault(ctx, &parsed),
        "approve" => handle_bot_approve(ctx, &parsed, obj, note),
        _ => bad_cmd(ctx, "Unsupported bot command verb"),
    }
}

fn handle_bot_recipes(ctx: &Batch3Context<'_>, parsed: &ParsedBotCommand) -> Response<Full<Bytes>> {
    let mut recipes = load_merged_recipes(ctx);
    if let Some(cat) = parsed.args.first() {
        if !ALLOWED_CATEGORIES.contains(&cat.as_str()) {
            return bad_cmd(ctx, &format!("Invalid studio category: {cat}"));
        }
        recipes.retain(|r| r.get("category").and_then(Value::as_str) == Some(cat.as_str()));
    }
    b3_ok(
        ctx,
        StatusCode::OK,
        &json!({
            "verb": "recipes",
            "mutating": false,
            "recipes": recipes,
        }),
    )
}

fn parse_csv_flag(raw: Option<&String>) -> Vec<String> {
    raw.map(|s| {
        s.split(',')
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(ToString::to_string)
            .collect()
    })
    .unwrap_or_default()
}

fn handle_bot_create(ctx: &Batch3Context<'_>, parsed: &ParsedBotCommand) -> Response<Full<Bytes>> {
    let Some(recipe_id) = parsed.args.first() else {
        return bad_cmd(
            ctx,
            "Usage: /bot create <recipeId> <studioName> [--locales ko,ja] [--platforms instagram,threads]",
        );
    };
    let studio_name = parsed
        .args
        .iter()
        .skip(1)
        .cloned()
        .collect::<Vec<_>>()
        .join(" ");
    let studio_name = studio_name.trim().to_string();
    if studio_name.is_empty() {
        return bad_cmd(
            ctx,
            "Usage: /bot create <recipeId> <studioName> [--locales ko,ja] [--platforms instagram,threads]",
        );
    }
    if studio_name.len() > 120 {
        return bad_cmd(ctx, "Studio name exceeds maximum length of 120 characters");
    }
    let Some(recipe) = find_recipe(ctx, recipe_id) else {
        return ctx.err(
            StatusCode::NOT_FOUND,
            "recipe_not_found",
            &format!("Bot recipe not found: {recipe_id}"),
        );
    };

    let locales = {
        let from_flag = parse_csv_flag(parsed.flags.get("locales"));
        if from_flag.is_empty() {
            recipe
                .get("locales")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(ToString::to_string)
                        .collect()
                })
                .unwrap_or_else(|| vec!["ko".to_string()])
        } else {
            from_flag
        }
    };
    let platforms = {
        let from_flag = parse_csv_flag(parsed.flags.get("platforms"));
        if from_flag.is_empty() {
            recipe
                .get("targetPlatforms")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(ToString::to_string)
                        .collect()
                })
                .unwrap_or_else(|| vec!["custom".to_string()])
        } else {
            for p in &from_flag {
                if !ALLOWED_PLATFORMS.contains(&p.as_str()) {
                    return bad_cmd(ctx, &format!("Invalid platform: {p}"));
                }
            }
            from_flag
        }
    };

    let studio_id = format!("studio-{}", &new_uuid()[..8]);
    let now = now_iso();
    let category = recipe
        .get("category")
        .and_then(Value::as_str)
        .unwrap_or("custom");
    let description = recipe
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or("Bot studio workspace");
    let mut tags = vec![recipe_id.clone()];
    tags.extend(platforms.iter().cloned());
    tags.extend(locales.iter().cloned());

    let studio = json!({
        "id": studio_id,
        "name": studio_name,
        "category": category,
        "description": format!("{description} (Platforms: {} · Locales: {})", platforms.join(", "), locales.join(", ")),
        "channelCount": platforms.len(),
        "tags": tags,
        "sessions": [],
        "deliverables": [],
        "createdAt": now,
        "updatedAt": now,
    });
    if let Ok(mut map) = ctx.state.studios.lock() {
        map.insert(studio_id, studio.clone());
    }
    persist_studios(ctx);

    b3_ok(
        ctx,
        StatusCode::CREATED,
        &json!({
            "verb": "create",
            "mutating": true,
            "recipeId": recipe_id,
            "studio": studio,
            "locales": locales,
            "platforms": platforms,
        }),
    )
}

fn handle_bot_run(ctx: &Batch3Context<'_>, parsed: &ParsedBotCommand) -> Response<Full<Bytes>> {
    let Some(studio_id) = parsed.args.first() else {
        return bad_cmd(ctx, "Usage: /bot run <studioId> <topic>");
    };
    let topic = parsed
        .args
        .iter()
        .skip(1)
        .cloned()
        .collect::<Vec<_>>()
        .join(" ");
    let topic = topic.trim().to_string();
    if topic.is_empty() {
        return bad_cmd(ctx, "Usage: /bot run <studioId> <topic>");
    }

    let recipe = parsed
        .flags
        .get("recipe")
        .and_then(|rid| find_recipe(ctx, rid));
    let stages: Vec<String> = recipe
        .as_ref()
        .and_then(|r| r.get("pipelineStages"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_else(|| {
            vec![
                "스카우트".to_string(),
                "초안 생성".to_string(),
                "육안·근거 검수".to_string(),
                "게시 승인".to_string(),
            ]
        });

    let mut result_pair: Option<(Value, Vec<Value>)> = None;
    let now = now_iso();
    if let Ok(mut map) = ctx.state.studios.lock()
        && let Some(studio) = map.get_mut(studio_id)
    {
        let studio_name = studio
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or(studio_id);
        let criteria_md = format!(
            "# 기준표 — {studio_name}\n\n- 주제: {topic}\n- 자동 생성 항목은 사람 확인 전까지 미검증 상태입니다.\n"
        );
        let progress_lines: Vec<String> = stages
            .iter()
            .enumerate()
            .map(|(i, s)| format!("- [{}] {s}", if i == 0 { "x" } else { " " }))
            .collect();
        let progress_md = format!("# 진행 현황 — {topic}\n\n{}\n", progress_lines.join("\n"));

        let session_id = format!("sess-{}", &new_uuid()[..8]);
        let session = json!({
            "id": session_id,
            "studioId": studio_id,
            "title": topic.chars().take(160).collect::<String>(),
            "status": "running",
            "model": "claude-sonnet-4-6",
            "provider": "anthropic",
            "effort": "medium",
            "contextUsedPct": 12,
            "activeCount": 1,
            "createdAt": now,
            "updatedAt": now,
        });

        let artifacts = vec![
            build_studio_deliverable(
                studio_id,
                &session_id,
                &format!("art-criteria-{}", &new_uuid()[..6]),
                ("기준표.md", "criteria"),
                criteria_md.as_bytes(),
                "봇이 생성한 기준표: 게시 기준·라이선스를 사람이 직접 확인해야 합니다.",
                &now,
            ),
            build_studio_deliverable(
                studio_id,
                &session_id,
                &format!("art-progress-{}", &new_uuid()[..6]),
                ("진행.md", "report"),
                progress_md.as_bytes(),
                "파이프라인 단계 진행 상태: 검수 단계 완료 전까지 미검증입니다.",
                &now,
            ),
        ];

        if let Some(obj) = studio.as_object_mut() {
            let sess_arr = obj
                .entry("sessions".to_string())
                .or_insert_with(|| json!([]))
                .as_array_mut();
            if let Some(arr) = sess_arr {
                arr.push(session.clone());
            }
            let deliv_arr = obj
                .entry("deliverables".to_string())
                .or_insert_with(|| json!([]))
                .as_array_mut();
            if let Some(arr) = deliv_arr {
                for d in &artifacts {
                    arr.push(d.clone());
                }
            }
            obj.insert("updatedAt".to_string(), Value::String(now));
        }
        result_pair = Some((session, artifacts));
    }

    let Some((session, artifacts)) = result_pair else {
        return ctx.err(
            StatusCode::NOT_FOUND,
            "studio_not_found",
            &format!("Studio not found: {studio_id}"),
        );
    };
    persist_studios(ctx);

    b3_ok(
        ctx,
        StatusCode::CREATED,
        &json!({
            "verb": "run",
            "mutating": true,
            "studioId": studio_id,
            "session": session,
            "artifacts": artifacts,
        }),
    )
}

fn build_studio_deliverable(
    studio_id: &str,
    session_id: &str,
    id: &str,
    (filename, kind): (&str, &str),
    content: &[u8],
    unverified_reason: &str,
    now: &str,
) -> Value {
    let sha = sha256_lower_hex(content);
    json!({
        "id": id,
        "artifactId": id,
        "studioId": studio_id,
        "sessionId": session_id,
        "filename": filename,
        "kind": kind,
        "mimeType": "text/markdown",
        "sizeBytes": content.len(),
        "sha256": sha,
        "contentBase64": encode_base64(content),
        "verificationStatus": "pending",
        "verified": false,
        "unverifiedReason": unverified_reason,
        "signOffHistory": [],
        "storageKey": format!("{id}.md"),
        "createdAt": now,
        "updatedAt": now,
    })
}

fn handle_bot_status(ctx: &Batch3Context<'_>, parsed: &ParsedBotCommand) -> Response<Full<Bytes>> {
    let Some(target_id) = parsed.args.first() else {
        let studios: Vec<Value> = ctx
            .state
            .studios
            .lock()
            .map(|m| m.values().cloned().collect())
            .unwrap_or_default();
        return b3_ok(
            ctx,
            StatusCode::OK,
            &json!({
                "verb": "status",
                "mutating": false,
                "studios": studios,
            }),
        );
    };

    if !is_valid_studio_id(target_id) {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_studio_id",
            "Invalid studio or session identifier",
        );
    }

    let found_studio = ctx
        .state
        .studios
        .lock()
        .ok()
        .and_then(|m| m.get(target_id).cloned());
    if let Some(studio) = found_studio {
        let sessions = studio
            .get("sessions")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        return b3_ok(
            ctx,
            StatusCode::OK,
            &json!({
                "verb": "status",
                "mutating": false,
                "studio": studio,
                "sessions": sessions,
            }),
        );
    }

    let found_session = ctx.state.studios.lock().ok().and_then(|m| {
        for studio in m.values() {
            if let Some(sessions) = studio.get("sessions").and_then(Value::as_array)
                && let Some(match_sess) = sessions
                    .iter()
                    .find(|s| s.get("id").and_then(Value::as_str) == Some(target_id))
            {
                return Some((studio.clone(), match_sess.clone()));
            }
        }
        None
    });
    if let Some((studio, session)) = found_session {
        return b3_ok(
            ctx,
            StatusCode::OK,
            &json!({
                "verb": "status",
                "mutating": false,
                "studio": studio,
                "session": session,
            }),
        );
    }

    ctx.err(
        StatusCode::NOT_FOUND,
        "status_target_not_found",
        &format!("Studio or session not found: {target_id}"),
    )
}

fn handle_bot_vault(ctx: &Batch3Context<'_>, parsed: &ParsedBotCommand) -> Response<Full<Bytes>> {
    let target_studio = parsed.args.first().map(String::as_str);
    let result = ctx.state.studios.lock().ok().and_then(|m| {
        if let Some(sid) = target_studio {
            let studio = m.get(sid)?;
            let items = studio
                .get("deliverables")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            Some(items)
        } else {
            let items = m
                .values()
                .flat_map(|s| {
                    s.get("deliverables")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default()
                })
                .collect();
            Some(items)
        }
    });
    let Some(items) = result else {
        return ctx.err(
            StatusCode::NOT_FOUND,
            "studio_not_found",
            "Studio not found",
        );
    };
    b3_ok(
        ctx,
        StatusCode::OK,
        &json!({
            "verb": "vault",
            "mutating": false,
            "items": items,
        }),
    )
}

fn handle_bot_approve(
    ctx: &Batch3Context<'_>,
    parsed: &ParsedBotCommand,
    obj: &serde_json::Map<String, Value>,
    note: Option<String>,
) -> Response<Full<Bytes>> {
    let Some(studio_id) = parsed.args.first() else {
        return bad_cmd(ctx, "Usage: /bot approve <studioId> <artifactId>");
    };
    let Some(artifact_id) = parsed.args.get(1) else {
        return bad_cmd(ctx, "Usage: /bot approve <studioId> <artifactId>");
    };
    if !is_human_approval_actor(ctx.actor) {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "bot_self_approval_denied",
            "Bot self-approval is forbidden: connection-verified human identity is required.",
        );
    }
    if obj.get("confirmedHuman").and_then(Value::as_bool) != Some(true) {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "human_confirmation_required",
            "Explicit human confirmation (confirmedHuman: true) is required for /bot approve",
        );
    }
    let Some(expected_sha) = obj.get("expectedSha256").and_then(Value::as_str) else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "expected_sha256_required",
            "expectedSha256 is required to confirm the reviewed deliverable digest",
        );
    };
    if !is_lower_sha256_hex(expected_sha) {
        return bad_cmd(
            ctx,
            "expectedSha256 must be a valid 64-character lowercase SHA-256 hex digest",
        );
    }

    let now = now_iso();
    let reviewer = ctx.actor.trim().to_string();
    let outcome = ctx.state.studios.lock().ok().and_then(|mut map| {
        let studio = map.get_mut(studio_id)?;
        let deliverables = studio.get_mut("deliverables")?.as_array_mut()?;
        let deliv = deliverables.iter_mut().find(|d| {
            d.get("artifactId").and_then(Value::as_str) == Some(artifact_id)
                || d.get("id").and_then(Value::as_str) == Some(artifact_id)
        })?;
        let actual_sha = deliv.get("sha256").and_then(Value::as_str).unwrap_or("");
        if !actual_sha.is_empty() && !safe_hex_equal(actual_sha, expected_sha) {
            return Some(Err("sha256_mismatch"));
        }
        if let Some(dobj) = deliv.as_object_mut() {
            dobj.insert(
                "verificationStatus".to_string(),
                Value::String("approved".to_string()),
            );
            dobj.insert("verified".to_string(), Value::Bool(true));
            dobj.insert("unverifiedReason".to_string(), Value::Null);
            let record = json!({
                "decision": "approved",
                "reviewer": reviewer,
                "note": note,
                "artifactSha256": expected_sha,
                "signedAt": now,
                "confirmedHuman": true,
            });
            if let Some(hist) = dobj
                .entry("signOffHistory".to_string())
                .or_insert_with(|| json!([]))
                .as_array_mut()
            {
                hist.push(record.clone());
            }
            dobj.insert("signOff".to_string(), record);
            dobj.insert("updatedAt".to_string(), Value::String(now));
        }
        Some(Ok(deliv.clone()))
    });

    match outcome {
        Some(Ok(deliverable)) => {
            persist_studios(ctx);
            b3_ok(
                ctx,
                StatusCode::OK,
                &json!({
                    "verb": "approve",
                    "mutating": true,
                    "deliverable": deliverable,
                }),
            )
        }
        Some(Err(_)) => ctx.err(
            StatusCode::CONFLICT,
            "sha256_mismatch",
            "expectedSha256 does not match deliverable digest",
        ),
        None => ctx.err(
            StatusCode::NOT_FOUND,
            "deliverable_not_found",
            "Studio or deliverable not found",
        ),
    }
}
