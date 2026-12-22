use std::collections::{BTreeMap, BTreeSet, HashSet};

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::migrate::{DbError, DeskDb};
use crate::read_bots::{MEMORY_INJECT_MAX_BYTES, MEMORY_INJECT_MAX_NOTES};
use crate::write::{now_millis, sha256_lower_hex, with_write_tx};
use crate::write_bots::{canonical_json_string, inspect_text_clean};

const DEFAULT_COUNTER_REVISION: i64 = 1;

/// Frozen provider binding snapshot bound to a bot and its generation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BindingSnapshot {
    pub bot_id: String,
    pub binding_id: String,
    pub binding_generation: i64,
    pub policy_epoch: i64,
    pub harness: String,
    pub model: String,
    pub auth_mode: String,
    pub vault_ref: Option<String>,
    pub endpoint: Option<String>,
    pub adapter: Option<String>,
    pub account_id: Option<String>,
}

/// Cache key determining whether an adapter's native provider thread can be reused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeSessionCacheKey {
    pub bot_id: String,
    pub conversation_id: String,
    pub binding_generation: i64,
    pub harness: String,
    pub model: String,
    pub account_id: Option<String>,
    pub endpoint: Option<String>,
    pub adapter: Option<String>,
    pub toolset_sha256: String,
    pub skillset_sha256: String,
    pub policy_epoch: i64,
    pub memory_generation: i64,
    pub conversation_prefix_len: usize,
}

/// Provider-neutral conversation message reconstructed from Desk storage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReconstructedMessage {
    pub message_id: String,
    pub conversation_id: String,
    pub seq: i64,
    pub role: String,
    pub content: String,
    pub linked_run_id: Option<String>,
    pub linked_approval_id: Option<String>,
    pub tool_events: Vec<Value>,
    pub created_at: i64,
}

/// Prepared turn context metadata, cache verdict, and neutral reconstruction payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreparedTurnContext {
    pub bot_id: String,
    pub conversation_id: String,
    pub turn_key: String,
    pub attempt: i64,
    pub binding: BindingSnapshot,
    pub cache_key: NativeSessionCacheKey,
    pub cache_hit: bool,
    pub cache_miss_reason: Option<String>,
    pub binding_generation: i64,
    pub memory_generation: i64,
    pub policy_epoch: i64,
    pub memory_pack_sha256: String,
    pub rendered_sha256: String,
    pub toolset_sha256: String,
    pub skillset_sha256: String,
    pub counter_revision: i64,
    pub input_token_bound: i64,
    pub memory_note_ids: Vec<String>,
    pub memory_rendered_text: String,
    pub active_skill_ids: Vec<String>,
    pub reconstructed_messages: Vec<ReconstructedMessage>,
}

/// Result of checking a turn observation's generation and in-flight tool reconciliation state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnObservationCheck {
    pub bot_id: String,
    pub valid: bool,
    pub binding_generation: i64,
    pub policy_epoch: i64,
    pub in_flight_call_id: Option<String>,
    pub uncertain: bool,
    pub reconcile_only: bool,
    pub redispatch_allowed: bool,
    pub receipt_outcome: Option<String>,
}

pub(crate) fn is_direct_api_harness(harness: &str) -> bool {
    matches!(
        harness,
        "anthropic-messages" | "openai-responses" | "google-generate-content"
    )
}

const NON_REGISTRY_BINDING_HARNESSES: &[&str] = &[
    "gemini",
    "grok",
    "ollama",
    "lmstudio",
    "acp",
    "openai-compat",
    "http-media",
];

pub(crate) fn is_supported_binding_harness(harness: &str) -> bool {
    af_protocol::providers::ProviderId::ALL
        .iter()
        .any(|provider| {
            let registration = provider.registration();
            registration.id == harness || registration.aliases.contains(&harness)
        })
        || NON_REGISTRY_BINDING_HARNESSES.contains(&harness)
}

fn is_valid_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn is_vendor_metadata_key(key: &str) -> bool {
    matches!(
        key.to_ascii_lowercase().as_str(),
        "resume_token"
            | "resumetoken"
            | "root_thread_id"
            | "rootthreadid"
            | "thread_id"
            | "threadid"
            | "native_thread_id"
            | "nativethreadid"
            | "reasoning"
            | "reasoning_blocks"
            | "reasoningblocks"
            | "reasoning_content"
            | "reasoningcontent"
            | "reasoning_summary"
            | "reasoningsummary"
            | "thinking"
            | "thinking_blocks"
            | "thinkingblocks"
            | "thinking_signature"
            | "thinkingsignature"
            | "thought"
            | "thoughts"
            | "signature"
            | "encrypted_content"
            | "encryptedcontent"
            | "native_tool_call_id"
            | "nativetoolcallid"
            | "native_tool_id"
            | "nativetoolid"
            | "native_call_id"
            | "nativecallid"
            | "tool_use_id"
            | "tooluseid"
            | "tool_call_id"
            | "toolcallid"
            | "provider_call_id"
            | "providercallid"
            | "vendor_call_id"
            | "vendorcallid"
            | "vendor_tool_id"
            | "vendortoolid"
            | "provider_metadata"
            | "providermetadata"
            | "vendor_metadata"
            | "vendormetadata"
            | "native_schema"
            | "nativeschema"
    )
}

fn is_reasoning_event_object(obj: &Map<String, Value>) -> bool {
    let tag = obj
        .get("type")
        .or_else(|| obj.get("kind"))
        .and_then(Value::as_str)
        .map(str::to_ascii_lowercase);
    matches!(
        tag.as_deref(),
        Some("reasoning" | "thinking" | "thought" | "redacted_thinking")
    )
}

fn sanitize_tool_event_value(val: &Value) -> Option<Value> {
    match val {
        Value::Object(map) => {
            if is_reasoning_event_object(map) {
                return None;
            }
            let mut clean = Map::new();
            for (k, v) in map {
                if is_vendor_metadata_key(k) {
                    continue;
                }
                if let Some(sanitized) = sanitize_tool_event_value(v) {
                    clean.insert(k.clone(), sanitized);
                }
            }
            Some(Value::Object(clean))
        }
        Value::Array(items) => {
            let mut out = Vec::new();
            for item in items {
                if let Some(sanitized) = sanitize_tool_event_value(item) {
                    out.push(sanitized);
                }
            }
            Some(Value::Array(out))
        }
        _ => Some(val.clone()),
    }
}

fn parse_neutral_tool_events(raw: Option<&str>) -> Vec<Value> {
    let Some(text) = raw else {
        return Vec::new();
    };
    let Ok(parsed) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    match parsed {
        Value::Array(items) => items
            .into_iter()
            .filter_map(|item| sanitize_tool_event_value(&item))
            .collect(),
        Value::Object(_) => sanitize_tool_event_value(&parsed).into_iter().collect(),
        _ => Vec::new(),
    }
}

fn strip_tag_blocks(input: &str, open_tag: &str, close_tag: &str) -> String {
    let lower = input.to_ascii_lowercase();
    let mut out = String::with_capacity(input.len());
    let mut pos = 0usize;
    while let Some(rel_open) = lower[pos..].find(open_tag) {
        let open_idx = pos + rel_open;
        out.push_str(&input[pos..open_idx]);
        let search_from = open_idx + open_tag.len();
        if let Some(rel_close) = lower[search_from..].find(close_tag) {
            pos = search_from + rel_close + close_tag.len();
        } else {
            pos = input.len();
            break;
        }
    }
    if pos < input.len() {
        out.push_str(&input[pos..]);
    }
    out
}

fn strip_vendor_reasoning_from_text(raw: &str) -> String {
    let mut text = raw.to_string();
    for (open_tag, close_tag) in [
        ("<|channel>thought", "<channel|>"),
        ("<think>", "</think>"),
        ("<thinking>", "</thinking>"),
        ("<reasoning>", "</reasoning>"),
        ("<thought>", "</thought>"),
    ] {
        text = strip_tag_blocks(&text, open_tag, close_tag);
    }
    for marker in [
        "<turn|>",
        "<|turn>",
        "<|im_end|>",
        "<|eot_id|>",
        "<|endoftext|>",
    ] {
        text = text.replace(marker, "");
    }
    text.trim().to_string()
}

struct BotMetaRow {
    bot_id: String,
    state: String,
    binding_id: Option<String>,
    binding_generation: i64,
    memory_generation: i64,
    policy_epoch: i64,
    memory_token_cap: Option<i64>,
}

fn load_bot_meta(conn: &Connection, bot_id_or_slug: &str) -> Result<BotMetaRow, DbError> {
    conn.query_row(
        "SELECT bot_id, state, binding_id, binding_generation, memory_generation, policy_epoch, memory_token_cap \
         FROM bots WHERE bot_id = ?1 OR slug = ?1 LIMIT 1",
        [bot_id_or_slug],
        |r| {
            Ok(BotMetaRow {
                bot_id: r.get(0)?,
                state: r.get(1)?,
                binding_id: r.get(2)?,
                binding_generation: r.get(3)?,
                memory_generation: r.get(4)?,
                policy_epoch: r.get(5)?,
                memory_token_cap: r.get(6)?,
            })
        },
    )
    .optional()?
    .ok_or_else(|| DbError::NotFound {
        code: "bot_not_found",
        message: format!("Bot {bot_id_or_slug} not found"),
    })
}

fn load_binding_snapshot(conn: &Connection, meta: &BotMetaRow) -> Result<BindingSnapshot, DbError> {
    let Some(ref binding_id) = meta.binding_id else {
        return Err(DbError::Conflict {
            code: "bot_binding_missing",
            message: format!("Bot {} has no provider binding", meta.bot_id),
        });
    };
    let snap = conn
        .query_row(
            "SELECT binding_id, harness, model, auth_mode, vault_ref, endpoint, adapter, account_id \
             FROM provider_bindings WHERE binding_id = ?1 LIMIT 1",
            [binding_id],
            |r| {
                Ok(BindingSnapshot {
                    bot_id: meta.bot_id.clone(),
                    binding_id: r.get(0)?,
                    binding_generation: meta.binding_generation,
                    policy_epoch: meta.policy_epoch,
                    harness: r.get(1)?,
                    model: r.get(2)?,
                    auth_mode: r.get(3)?,
                    vault_ref: r.get(4)?,
                    endpoint: r.get(5)?,
                    adapter: r.get(6)?,
                    account_id: r.get(7)?,
                })
            },
        )
        .optional()?
        .ok_or_else(|| DbError::NotFound {
            code: "binding_not_found",
            message: format!("Provider binding {binding_id} not found"),
        })?;
    if !is_supported_binding_harness(&snap.harness) {
        return Err(DbError::InvalidInput {
            code: "unsupported_harness",
            message: format!("Harness '{}' is not supported", snap.harness),
        });
    }
    Ok(snap)
}

fn compute_authoritative_skillset(
    conn: &Connection,
    bot_id: &str,
    active_filter: Option<&[String]>,
) -> Result<(String, Vec<String>), DbError> {
    let mut pin_rows: BTreeMap<String, (String, String, String)> = BTreeMap::new();
    {
        let mut stmt = conn.prepare(
            "SELECT skill_id, git_commit, tree_sha256, pinned_by \
             FROM bot_skills WHERE bot_id = ?1 ORDER BY skill_id ASC",
        )?;
        let rows = stmt.query_map([bot_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                (
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ),
            ))
        })?;
        for row in rows {
            let (sid, val) = row?;
            pin_rows.insert(sid, val);
        }
    }

    let mut cat_rows: BTreeMap<String, (String, String)> = BTreeMap::new();
    {
        let mut stmt = conn.prepare(
            "SELECT skill_id, git_commit, tree_sha256 \
             FROM bot_skill_catalog WHERE bot_id = ?1 ORDER BY skill_id ASC",
        )?;
        let rows = stmt.query_map([bot_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                (r.get::<_, String>(1)?, r.get::<_, String>(2)?),
            ))
        })?;
        for row in rows {
            let (sid, val) = row?;
            cat_rows.insert(sid, val);
        }
    }

    let mut all_ids = BTreeSet::new();
    all_ids.extend(pin_rows.keys().cloned());
    all_ids.extend(cat_rows.keys().cloned());

    for skill_id in &all_ids {
        let Some((pin_commit, pin_tree, _)) = pin_rows.get(skill_id) else {
            return Err(DbError::Conflict {
                code: "skill_pin_conflict",
                message: format!(
                    "Catalog entry exists without authoritative pin in bot_skills for ({bot_id}, {skill_id})"
                ),
            });
        };
        if let Some((cat_commit, cat_tree)) = cat_rows.get(skill_id)
            && (pin_commit != cat_commit || pin_tree != cat_tree)
        {
            return Err(DbError::Conflict {
                code: "skill_pin_conflict",
                message: format!(
                    "Conflicting pins between bot_skills and bot_skill_catalog for ({bot_id}, {skill_id})"
                ),
            });
        }
    }

    let selected_ids: Vec<String> = match active_filter {
        Some(filter) => {
            let mut uniq = BTreeSet::new();
            for sid in filter {
                if !pin_rows.contains_key(sid) {
                    return Err(DbError::Conflict {
                        code: "skill_not_pinned",
                        message: format!("Requested active skill {sid} is not pinned for {bot_id}"),
                    });
                }
                uniq.insert(sid.clone());
            }
            uniq.into_iter().collect()
        }
        None => pin_rows.keys().cloned().collect(),
    };

    let mut canonical_entries = Vec::with_capacity(selected_ids.len());
    for sid in &selected_ids {
        if let Some((commit, tree, pinned_by)) = pin_rows.get(sid) {
            canonical_entries.push(json!({
                "skillId": sid,
                "gitCommit": commit,
                "treeSha256": tree,
                "pinnedBy": pinned_by
            }));
        }
    }
    let skillset_sha256 =
        sha256_lower_hex(canonical_json_string(&Value::Array(canonical_entries)).as_bytes());
    Ok((skillset_sha256, selected_ids))
}

fn compute_toolset_sha256(
    conn: &Connection,
    bot_id: &str,
    input: &Value,
) -> Result<(String, usize), DbError> {
    let tools_val = input.get("tools").or_else(|| input.get("registeredTools"));
    let explicit_sha = input
        .get("toolsetSha256")
        .or_else(|| input.get("toolset_sha256"))
        .and_then(Value::as_str);

    if let Some(sha) = explicit_sha
        && !is_valid_sha256_hex(sha)
    {
        return Err(DbError::InvalidInput {
            code: "invalid_toolset_sha256",
            message: "toolsetSha256 must be 64 lowercase hex characters".to_string(),
        });
    }

    let mut capabilities = Vec::new();
    {
        let mut stmt = conn.prepare(
            "SELECT capability, scope_json FROM bot_capabilities WHERE bot_id = ?1 ORDER BY capability ASC",
        )?;
        let rows = stmt.query_map([bot_id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (cap, scope_raw) = row?;
            let scope_parsed: Value =
                serde_json::from_str(&scope_raw).map_err(|err| DbError::InvalidInput {
                    code: "invalid_capability_scope_json",
                    message: format!("Invalid scope_json for capability {cap}: {err}"),
                })?;
            capabilities.push(json!({
                "capability": cap,
                "scope": scope_parsed
            }));
        }
    }

    let mut connections = Vec::new();
    {
        let mut stmt = conn.prepare(
            "SELECT connector_id, tool_manifest_sha256, verified_read_only \
             FROM bot_connections WHERE bot_id = ?1 ORDER BY connector_id ASC",
        )?;
        let rows = stmt.query_map([bot_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)? != 0,
            ))
        })?;
        for row in rows {
            let (cid, manifest_sha, ro) = row?;
            connections.push(json!({
                "connectorId": cid,
                "toolManifestSha256": manifest_sha,
                "verifiedReadOnly": ro
            }));
        }
    }

    let mut tool_canonicals: Vec<(String, String, Value)> = Vec::new();
    if let Some(arr) = tools_val.and_then(Value::as_array) {
        for item in arr {
            let name = item
                .get("tool")
                .or_else(|| item.get("name"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let canon = canonical_json_string(item);
            tool_canonicals.push((name, canon, item.clone()));
        }
        tool_canonicals.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    } else if tools_val.is_some() {
        return Err(DbError::InvalidInput {
            code: "invalid_tools",
            message: "tools must be an array".to_string(),
        });
    }

    let sorted_tools: Vec<Value> = tool_canonicals.into_iter().map(|(_, _, v)| v).collect();
    let payload = json!({
        "capabilities": capabilities,
        "connections": connections,
        "tools": sorted_tools
    });
    let canon_payload = canonical_json_string(&payload);
    let computed = sha256_lower_hex(canon_payload.as_bytes());
    if let Some(sha) = explicit_sha
        && sha != computed
    {
        return Err(DbError::Conflict {
            code: "toolset_sha256_mismatch",
            message: "Provided toolsetSha256 does not match deterministic toolset hash".to_string(),
        });
    }
    Ok((computed, canon_payload.len()))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectBotMemoryPack {
    pub rendered_text: String,
    pub memory_pack_sha256: String,
    pub rendered_sha256: String,
    pub note_ids: Vec<String>,
}

struct ScopedMemorySummary {
    memory_pack_sha256: String,
    rendered_sha256: String,
    rendered_text: String,
    note_ids: Vec<String>,
    estimated_tokens: i64,
}

fn extract_allowed_scopes(input: &Value) -> Result<Option<HashSet<String>>, DbError> {
    let mut scopes = HashSet::new();
    let mut has_filter = false;
    if let Some(arr) = input
        .get("allowedScopes")
        .or_else(|| input.get("allowed_scopes"))
    {
        let Some(items) = arr.as_array() else {
            return Err(DbError::InvalidInput {
                code: "invalid_allowed_scopes",
                message: "allowedScopes must be an array of strings".to_string(),
            });
        };
        has_filter = true;
        for item in items {
            let Some(s) = item.as_str() else {
                return Err(DbError::InvalidInput {
                    code: "invalid_allowed_scopes",
                    message: "allowedScopes entries must be strings".to_string(),
                });
            };
            scopes.insert(s.to_string());
        }
    }
    if let Some(single) = input
        .get("scopeRef")
        .or_else(|| input.get("scope_ref"))
        .and_then(Value::as_str)
    {
        has_filter = true;
        scopes.insert(single.to_string());
    }
    if has_filter {
        Ok(Some(scopes))
    } else {
        Ok(None)
    }
}

fn compare_utf16_code_units(a: &str, b: &str) -> std::cmp::Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

fn build_scoped_memory_pack_on_conn(
    conn: &Connection,
    bot_id: &str,
    now: i64,
    allowed_scopes: Option<&HashSet<String>>,
    effective_cap: Option<i64>,
    prior_units: &[crate::memory_scope::PriorInstructionUnit],
) -> Result<ScopedMemorySummary, DbError> {
    struct MemoryCandidate {
        note_id: String,
        rev: i64,
        title: String,
        body: String,
        body_sha256: String,
        provenance: String,
        source_ref: Option<String>,
        pinned: bool,
        priority: i64,
        updated_at: i64,
        scope_ref: Option<String>,
    }

    let mut stmt = conn.prepare(
        "SELECT n.note_id, n.rev, n.title, n.body, n.body_sha256, n.provenance, n.source_ref, \
         n.pinned, n.priority, n.updated_at, n.scope_ref \
         FROM p4_bot_memory_notes n \
         LEFT JOIN bot_memory_tombstones t ON t.bot_id = n.bot_id AND t.note_id = n.note_id \
         WHERE n.bot_id = ?1 AND t.note_id IS NULL \
         AND n.status = 'active' AND n.provenance IN ('owner', 'verified') \
         AND (n.expires_at IS NULL OR n.expires_at > ?2)",
    )?;
    let mut candidates: Vec<MemoryCandidate> = stmt
        .query_map(params![bot_id, now], |r| {
            Ok(MemoryCandidate {
                note_id: r.get(0)?,
                rev: r.get(1)?,
                title: r.get(2)?,
                body: r.get(3)?,
                body_sha256: r.get(4)?,
                provenance: r.get(5)?,
                source_ref: r.get(6)?,
                pinned: r.get::<_, i64>(7)? != 0,
                priority: r.get(8)?,
                updated_at: r.get(9)?,
                scope_ref: r.get(10)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;

    if let Some(allowed) = allowed_scopes {
        candidates.retain(|c| c.scope_ref.as_ref().is_none_or(|s| allowed.contains(s)));
    }

    candidates.sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then_with(|| (b.provenance == "owner").cmp(&(a.provenance == "owner")))
            .then_with(|| b.priority.cmp(&a.priority))
            .then_with(|| b.updated_at.cmp(&a.updated_at))
            .then_with(|| compare_utf16_code_units(&a.note_id, &b.note_id))
    });

    let mut entries = String::new();
    let mut pack_seeds = Vec::new();
    let mut note_ids = Vec::new();
    let mut total_bytes = 0usize;
    let mut deduper = crate::memory_scope::StructuredMemoryDeduper::new(prior_units);

    for cand in candidates {
        if note_ids.len() >= MEMORY_INJECT_MAX_NOTES {
            break;
        }
        let Some(prepared) = deduper.prepare_note(&crate::memory_scope::MemoryNoteCandidate {
            bot_id,
            note_id: &cand.note_id,
            rev: cand.rev,
            title: &cand.title,
            body: &cand.body,
            body_sha256: &cand.body_sha256,
            provenance: &cand.provenance,
            source_ref: cand.source_ref.as_deref(),
            scope_ref: cand.scope_ref.as_deref(),
        }) else {
            continue;
        };
        let entry = crate::read_bots::format_memory_pack_entry(
            &cand.note_id,
            &cand.provenance,
            &prepared.title,
            &prepared.body,
        );
        let entry_bytes = entry.len();
        let next_entries_bytes = total_bytes + entry_bytes;
        let next_wrapped_bytes =
            next_entries_bytes + crate::read_bots::UNTRUSTED_MEMORY_PACK_OVERHEAD_BYTES;
        if next_wrapped_bytes > MEMORY_INJECT_MAX_BYTES {
            continue;
        }
        let next_tokens = next_wrapped_bytes.div_ceil(3) as i64;
        if let Some(cap) = effective_cap
            && next_tokens > cap
        {
            continue;
        }
        total_bytes = next_entries_bytes;
        entries.push_str(&entry);
        deduper.accept_note(&prepared);
        pack_seeds.push(format!("{}:{}", cand.note_id, cand.body_sha256));
        note_ids.push(cand.note_id);
    }

    let rendered = crate::read_bots::wrap_untrusted_memory_pack(&entries);
    let rendered_bytes = rendered.len();
    Ok(ScopedMemorySummary {
        memory_pack_sha256: sha256_lower_hex(pack_seeds.join("\n").as_bytes()),
        rendered_sha256: sha256_lower_hex(rendered.as_bytes()),
        rendered_text: rendered,
        note_ids,
        estimated_tokens: rendered_bytes.div_ceil(3) as i64,
    })
}

fn load_neutral_conversation_messages(
    conn: &Connection,
    bot_id: &str,
    conversation_id: &str,
) -> Result<Vec<ReconstructedMessage>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT message_id, conversation_id, seq, role, content, linked_run_id, \
         linked_approval_id, tool_events_json, created_at \
         FROM bot_chat_messages \
         WHERE bot_id = ?1 AND conversation_id = ?2 \
         ORDER BY seq ASC, created_at ASC",
    )?;
    let rows = stmt
        .query_map(params![bot_id, conversation_id], |r| {
            let content_raw: String = r.get(4)?;
            let tools_raw: Option<String> = r.get(7)?;
            Ok(ReconstructedMessage {
                message_id: r.get(0)?,
                conversation_id: r.get(1)?,
                seq: r.get(2)?,
                role: r.get(3)?,
                content: strip_vendor_reasoning_from_text(&content_raw),
                linked_run_id: r.get(5)?,
                linked_approval_id: r.get(6)?,
                tool_events: parse_neutral_tool_events(tools_raw.as_deref()),
                created_at: r.get(8)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn evaluate_cache_match(
    input: &Value,
    current: &NativeSessionCacheKey,
) -> Result<(bool, Option<String>), DbError> {
    if input
        .get("restarted")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        return Ok((false, Some("process_restarted".to_string())));
    }
    if input
        .get("threadLost")
        .or_else(|| input.get("thread_lost"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        return Ok((false, Some("thread_lost".to_string())));
    }
    let cached_val = input
        .get("cachedKey")
        .or_else(|| input.get("cached_key"))
        .or_else(|| input.get("nativeCacheKey"))
        .or_else(|| input.get("native_cache_key"));
    let Some(raw_cached) = cached_val else {
        return Ok((false, Some("no_cached_key".to_string())));
    };
    if raw_cached.is_null() {
        return Ok((false, Some("no_cached_key".to_string())));
    }
    let cached: NativeSessionCacheKey =
        serde_json::from_value(raw_cached.clone()).map_err(|err| DbError::InvalidInput {
            code: "invalid_cached_key",
            message: format!("Invalid cachedKey: {err}"),
        })?;
    if cached.bot_id != current.bot_id {
        return Ok((false, Some("bot_id_changed".to_string())));
    }
    if cached.conversation_id != current.conversation_id {
        return Ok((false, Some("conversation_id_changed".to_string())));
    }
    if cached.binding_generation != current.binding_generation {
        return Ok((false, Some("binding_generation_changed".to_string())));
    }
    if cached.harness != current.harness || cached.model != current.model {
        return Ok((false, Some("provider_or_model_changed".to_string())));
    }
    if cached.account_id != current.account_id || cached.endpoint != current.endpoint {
        return Ok((false, Some("account_or_endpoint_changed".to_string())));
    }
    if cached.adapter != current.adapter {
        return Ok((false, Some("adapter_changed".to_string())));
    }
    if cached.toolset_sha256 != current.toolset_sha256 {
        return Ok((false, Some("toolset_changed".to_string())));
    }
    if cached.skillset_sha256 != current.skillset_sha256 {
        return Ok((false, Some("skillset_changed".to_string())));
    }
    if cached.policy_epoch != current.policy_epoch {
        return Ok((false, Some("policy_epoch_changed".to_string())));
    }
    if cached.memory_generation != current.memory_generation {
        return Ok((false, Some("memory_generation_changed".to_string())));
    }
    if cached.conversation_prefix_len != current.conversation_prefix_len {
        return Ok((false, Some("conversation_prefix_changed".to_string())));
    }
    Ok((true, None))
}

impl DeskDb {
    pub fn direct_bot_memory(
        &self,
        bot_id: &str,
        project: Option<(&str, &std::path::Path)>,
        prior_units: &[crate::memory_scope::PriorInstructionUnit],
    ) -> Result<Option<DirectBotMemoryPack>, DbError> {
        self.with_conn(|conn| {
            let cap: Option<i64> = conn.query_row(
                "SELECT memory_token_cap FROM bots WHERE bot_id = ?1",
                [bot_id],
                |row| row.get(0),
            )?;
            let mut allowed = HashSet::new();
            if let Some((id, cwd)) = project
                && crate::read_bots::bot_flag_on_conn(conn, "bot_project_id", bot_id)?
                    .as_deref()
                    .map(str::trim)
                    == Some(id)
                && let Some(path) = conn
                    .query_row(
                        "SELECT path FROM projects WHERE id = ?1 AND archived_at IS NULL",
                        [id],
                        |row| row.get::<_, String>(0),
                    )
                    .optional()?
                && std::path::Path::new(&path) == cwd
                && cwd.is_dir()
            {
                allowed.insert(id.to_owned());
            }
            let pack = build_scoped_memory_pack_on_conn(
                conn,
                bot_id,
                now_millis(),
                Some(&allowed),
                cap,
                prior_units,
            )?;
            Ok((!pack.note_ids.is_empty()).then_some(DirectBotMemoryPack {
                rendered_text: pack.rendered_text,
                memory_pack_sha256: pack.memory_pack_sha256,
                rendered_sha256: pack.rendered_sha256,
                note_ids: pack.note_ids,
            }))
        })
    }

    /// Prepares a deterministic turn context, evaluates native session cache validity,
    /// reconstructs provider-neutral chat history on cache miss, and persists hashes to `bot_turn_contexts`.
    pub fn prepare_bot_turn_context(&self, bot_id: &str, input: &Value) -> Result<Value, DbError> {
        let now_override = input
            .get("nowOverride")
            .or_else(|| input.get("now_override"))
            .or_else(|| input.get("now"))
            .and_then(Value::as_i64);
        let token_cap_override = input
            .get("tokenCap")
            .or_else(|| input.get("token_cap"))
            .or_else(|| input.get("memoryTokenCap"))
            .or_else(|| input.get("memory_token_cap"))
            .and_then(Value::as_i64);
        if token_cap_override.is_some_and(|c| c < 0) {
            return Err(DbError::InvalidInput {
                code: "invalid_memory_token_cap",
                message: "tokenCap must be non-negative".to_string(),
            });
        }
        let counter_revision = input
            .get("counterRevision")
            .or_else(|| input.get("counter_revision"))
            .and_then(Value::as_i64)
            .unwrap_or(DEFAULT_COUNTER_REVISION);
        if counter_revision < 0 {
            return Err(DbError::InvalidInput {
                code: "invalid_counter_revision",
                message: "counterRevision must be non-negative".to_string(),
            });
        }
        let essential_tokens = input
            .get("essentialTokens")
            .or_else(|| input.get("essential_tokens"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        if essential_tokens < 0 {
            return Err(DbError::InvalidInput {
                code: "invalid_essential_tokens",
                message: "essentialTokens must be non-negative".to_string(),
            });
        }
        let allowed_scopes = extract_allowed_scopes(input)?;
        let active_skill_filter: Option<Vec<String>> = match input
            .get("activeSkillIds")
            .or_else(|| input.get("active_skill_ids"))
        {
            Some(v) => {
                let Some(arr) = v.as_array() else {
                    return Err(DbError::InvalidInput {
                        code: "invalid_active_skill_ids",
                        message: "activeSkillIds must be an array of strings".to_string(),
                    });
                };
                let mut out = Vec::with_capacity(arr.len());
                for item in arr {
                    let Some(s) = item.as_str() else {
                        return Err(DbError::InvalidInput {
                            code: "invalid_active_skill_ids",
                            message: "activeSkillIds entries must be strings".to_string(),
                        });
                    };
                    out.push(s.to_string());
                }
                Some(out)
            }
            None => None,
        };

        let resolved_meta = self.with_conn(|conn| load_bot_meta(conn, bot_id))?;
        if resolved_meta.state == "archived" {
            return Err(DbError::Conflict {
                code: "bot_archived",
                message: format!("Bot {} is archived", resolved_meta.bot_id),
            });
        }
        if resolved_meta.state == "estopped" {
            return Err(DbError::Forbidden {
                code: "estop_active",
                message: format!("Bot {} is estopped", resolved_meta.bot_id),
            });
        }

        let canonical_bot_id = resolved_meta.bot_id.clone();
        let turn_key = match input
            .get("turnKey")
            .or_else(|| input.get("turn_key"))
            .and_then(Value::as_str)
        {
            Some(s) => {
                let trimmed = s.trim();
                if trimmed.is_empty() {
                    return Err(DbError::InvalidInput {
                        code: "invalid_turn_key",
                        message: "turnKey must be non-empty".to_string(),
                    });
                }
                inspect_text_clean(trimmed)?;
                trimmed.to_string()
            }
            None => format!("turn-{}", now_millis()),
        };

        let explicit_conversation_id = match input
            .get("conversationId")
            .or_else(|| input.get("conversation_id"))
            .and_then(Value::as_str)
        {
            Some(s) => {
                let trimmed = s.trim();
                if trimmed.is_empty() {
                    return Err(DbError::InvalidInput {
                        code: "invalid_conversation_id",
                        message: "conversationId must be non-empty".to_string(),
                    });
                }
                inspect_text_clean(trimmed)?;
                Some(trimmed.to_string())
            }
            None => None,
        };

        let now = now_override.unwrap_or_else(now_millis);
        if now < 0 {
            return Err(DbError::InvalidInput {
                code: "invalid_timestamp",
                message: "Timestamp must be non-negative".to_string(),
            });
        }

        let prepared = self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let meta = load_bot_meta(tx, &canonical_bot_id)?;
                if meta.state == "archived" {
                    return Err(DbError::Conflict {
                        code: "bot_archived",
                        message: format!("Bot {} is archived", meta.bot_id),
                    });
                }
                if meta.state == "estopped" {
                    return Err(DbError::Forbidden {
                        code: "estop_active",
                        message: format!("Bot {} is estopped", meta.bot_id),
                    });
                }

                let conversation_id = match explicit_conversation_id.as_deref() {
                    Some(cid) => cid.to_string(),
                    None => crate::write_bots::resolve_default_bot_conversation_id_on_conn(
                        tx,
                        &canonical_bot_id,
                    )?,
                };

                let conv_owner: Option<String> = tx
                    .query_row(
                        "SELECT bot_id FROM bot_conversations WHERE conversation_id = ?1 LIMIT 1",
                        [&conversation_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                if let Some(owner) = conv_owner
                    && owner != meta.bot_id
                {
                    return Err(DbError::Conflict {
                        code: "conversation_bot_mismatch",
                        message: format!("Conversation {conversation_id} belongs to another bot"),
                    });
                }

                let binding = load_binding_snapshot(tx, &meta)?;
                let effective_cap = token_cap_override.or(meta.memory_token_cap);
                let memory_summary = build_scoped_memory_pack_on_conn(
                    tx,
                    &meta.bot_id,
                    now,
                    allowed_scopes.as_ref(),
                    effective_cap,
                    &[],
                )?;
                let (toolset_sha256, toolset_bytes) =
                    compute_toolset_sha256(tx, &meta.bot_id, input)?;
                let (skillset_sha256, active_skill_ids) = compute_authoritative_skillset(
                    tx,
                    &meta.bot_id,
                    active_skill_filter.as_deref(),
                )?;

                let neutral_messages =
                    load_neutral_conversation_messages(tx, &meta.bot_id, &conversation_id)?;
                let prefix_len = neutral_messages.len();

                let cache_key = NativeSessionCacheKey {
                    bot_id: meta.bot_id.clone(),
                    conversation_id: conversation_id.clone(),
                    binding_generation: meta.binding_generation,
                    harness: binding.harness.clone(),
                    model: binding.model.clone(),
                    account_id: binding.account_id.clone(),
                    endpoint: binding.endpoint.clone(),
                    adapter: binding.adapter.clone(),
                    toolset_sha256: toolset_sha256.clone(),
                    skillset_sha256: skillset_sha256.clone(),
                    policy_epoch: meta.policy_epoch,
                    memory_generation: meta.memory_generation,
                    conversation_prefix_len: prefix_len,
                };

                let (cache_hit, cache_miss_reason) = evaluate_cache_match(input, &cache_key)?;
                let reconstructed_messages = if cache_hit {
                    Vec::new()
                } else {
                    neutral_messages
                };

                let messages_bytes: usize = reconstructed_messages
                    .iter()
                    .map(|m| m.role.len() + m.content.len())
                    .sum();
                let input_token_bound = memory_summary.estimated_tokens
                    + (messages_bytes + toolset_bytes).div_ceil(3) as i64
                    + essential_tokens;

                let attempt: i64 = tx.query_row(
                    "SELECT COALESCE(MAX(attempt), 0) + 1 FROM bot_turn_contexts \
                     WHERE bot_id = ?1 AND turn_key = ?2",
                    params![meta.bot_id, turn_key],
                    |r| r.get(0),
                )?;

                tx.execute(
                    "INSERT INTO bot_turn_contexts ( \
                        bot_id, turn_key, attempt, binding_generation, memory_generation, \
                        policy_epoch, memory_pack_sha256, rendered_sha256, toolset_sha256, \
                        skillset_sha256, counter_revision, input_token_bound \
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                    params![
                        meta.bot_id,
                        turn_key,
                        attempt,
                        meta.binding_generation,
                        meta.memory_generation,
                        meta.policy_epoch,
                        memory_summary.memory_pack_sha256,
                        memory_summary.rendered_sha256,
                        toolset_sha256,
                        skillset_sha256,
                        counter_revision,
                        input_token_bound
                    ],
                )?;

                Ok(PreparedTurnContext {
                    bot_id: meta.bot_id,
                    conversation_id,
                    turn_key,
                    attempt,
                    binding,
                    cache_key,
                    cache_hit,
                    cache_miss_reason,
                    binding_generation: meta.binding_generation,
                    memory_generation: meta.memory_generation,
                    policy_epoch: meta.policy_epoch,
                    memory_pack_sha256: memory_summary.memory_pack_sha256,
                    rendered_sha256: memory_summary.rendered_sha256,
                    toolset_sha256,
                    skillset_sha256,
                    counter_revision,
                    input_token_bound,
                    memory_note_ids: memory_summary.note_ids,
                    memory_rendered_text: memory_summary.rendered_text,
                    active_skill_ids,
                    reconstructed_messages,
                })
            })
        })?;

        Ok(serde_json::to_value(prepared)?)
    }

    /// Lists persisted `bot_turn_contexts` rows for a bot, optionally filtered by `turn_key`.
    pub fn list_bot_turn_contexts(
        &self,
        bot_id: &str,
        turn_key: Option<&str>,
    ) -> Result<Vec<Value>, DbError> {
        let tk = turn_key.map(ToString::to_string);
        self.with_conn(|conn| {
            let meta = load_bot_meta(conn, bot_id)?;
            let mut stmt = conn.prepare(
                "SELECT bot_id, turn_key, attempt, binding_generation, memory_generation, \
                 policy_epoch, memory_pack_sha256, rendered_sha256, toolset_sha256, \
                 skillset_sha256, counter_revision, input_token_bound \
                 FROM bot_turn_contexts \
                 WHERE bot_id = ?1 AND (?2 IS NULL OR turn_key = ?2) \
                 ORDER BY turn_key ASC, attempt ASC",
            )?;
            let rows = stmt
                .query_map(params![meta.bot_id, tk.as_deref()], |r| {
                    Ok(json!({
                        "botId": r.get::<_, String>(0)?,
                        "turnKey": r.get::<_, String>(1)?,
                        "attempt": r.get::<_, i64>(2)?,
                        "bindingGeneration": r.get::<_, i64>(3)?,
                        "memoryGeneration": r.get::<_, i64>(4)?,
                        "policyEpoch": r.get::<_, i64>(5)?,
                        "memoryPackSha256": r.get::<_, String>(6)?,
                        "renderedSha256": r.get::<_, String>(7)?,
                        "toolsetSha256": r.get::<_, String>(8)?,
                        "skillsetSha256": r.get::<_, String>(9)?,
                        "counterRevision": r.get::<_, i64>(10)?,
                        "inputTokenBound": r.get::<_, i64>(11)?
                    }))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// Validates that a turn observation matches the bot's live `binding_generation` and
    /// `policy_epoch`, and flags unreceipted `bot_tool_intents` as uncertain (reconcile-only).
    pub fn validate_turn_observation_generation(
        &self,
        bot_id: &str,
        binding_generation: i64,
        policy_epoch: i64,
        in_flight_call_id: Option<&str>,
    ) -> Result<Value, DbError> {
        if binding_generation < 1 {
            return Err(DbError::InvalidInput {
                code: "invalid_binding_generation",
                message: "bindingGeneration must be >= 1".to_string(),
            });
        }
        if policy_epoch < 1 {
            return Err(DbError::InvalidInput {
                code: "invalid_policy_epoch",
                message: "policyEpoch must be >= 1".to_string(),
            });
        }
        let check = self.with_conn(|conn| {
            let meta = load_bot_meta(conn, bot_id)?;
            if binding_generation != meta.binding_generation {
                return Err(DbError::Conflict {
                    code: "stale_binding_generation",
                    message: format!(
                        "Observed bindingGeneration {binding_generation} does not match live {}",
                        meta.binding_generation
                    ),
                });
            }
            if policy_epoch != meta.policy_epoch {
                return Err(DbError::Conflict {
                    code: "stale_policy_epoch",
                    message: format!(
                        "Observed policyEpoch {policy_epoch} does not match live {}",
                        meta.policy_epoch
                    ),
                });
            }

            let Some(call_id) = in_flight_call_id.map(str::trim).filter(|s| !s.is_empty()) else {
                return Ok(TurnObservationCheck {
                    bot_id: meta.bot_id,
                    valid: true,
                    binding_generation: meta.binding_generation,
                    policy_epoch: meta.policy_epoch,
                    in_flight_call_id: None,
                    uncertain: false,
                    reconcile_only: false,
                    redispatch_allowed: false,
                    receipt_outcome: None,
                });
            };

            let intent_owner: Option<String> = conn
                .query_row(
                    "SELECT bot_id FROM bot_tool_intents WHERE call_id = ?1 LIMIT 1",
                    [call_id],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(owner_bot) = intent_owner else {
                return Err(DbError::NotFound {
                    code: "tool_intent_not_found",
                    message: format!("Tool intent {call_id} not found"),
                });
            };
            if owner_bot != meta.bot_id {
                return Err(DbError::Conflict {
                    code: "tool_intent_bot_mismatch",
                    message: format!("Tool intent {call_id} belongs to another bot"),
                });
            }

            let receipt_outcome: Option<String> = conn
                .query_row(
                    "SELECT outcome FROM bot_tool_receipts WHERE call_id = ?1 LIMIT 1",
                    [call_id],
                    |r| r.get(0),
                )
                .optional()?;
            let uncertain = receipt_outcome.is_none();

            Ok(TurnObservationCheck {
                bot_id: meta.bot_id,
                valid: true,
                binding_generation: meta.binding_generation,
                policy_epoch: meta.policy_epoch,
                in_flight_call_id: Some(call_id.to_string()),
                uncertain,
                reconcile_only: uncertain,
                redispatch_allowed: false,
                receipt_outcome,
            })
        })?;

        Ok(serde_json::to_value(check)?)
    }
}
