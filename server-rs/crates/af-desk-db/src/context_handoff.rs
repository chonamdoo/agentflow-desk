use std::collections::{HashMap, HashSet};

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::migrate::{DbError, DeskDb};
use crate::models::{SessionRecord, serialize_session_record_value};
use crate::read::get_session_on_conn;
use crate::write::{append_event_on_conn, new_uuid, now_iso, with_write_tx};
use crate::write_sessions::{
    TurnEffortPatch, ensure_session_mutable, forget_session_login_on_conn,
    normalize_session_provider_id, pm_delegation_isolation_flag_key,
    sync_item_search_by_id_on_conn,
};

pub const CONTEXT_HANDOFF_NOTICE_CODE: &str = "context_handoff";
pub const CONTEXT_HANDOFF_NOTE_FLAG_PREFIX: &str = "context_handoff_note:";
pub const CONTEXT_HANDOFF_TURN_PREFIX: &str = "context-handoff:";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextHandoffHop {
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_display_name: Option<String>,
    pub switched_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionContextHandoff {
    pub seq_index: i64,
    pub sources: Vec<ContextHandoffHop>,
    pub target: ContextHandoffHop,
    pub updated_at: String,
}

pub struct ContextHandoffCommitInput<'a> {
    pub session_id: &'a str,
    pub target_provider: &'a str,
    pub target_model: Option<&'a str>,
    pub target_account_id: Option<&'a str>,
    pub effort: TurnEffortPatch,
    pub target_account_display_name: Option<&'a str>,
    pub current_account_display_name: Option<&'a str>,
    pub note: Option<&'a str>,
    pub clear_service_tier: bool,
    pub allow_mobile_switch_check: Option<&'a std::path::Path>,
    pub pre_commit_check: Option<Box<dyn FnOnce() -> Result<(), DbError> + 'a>>,
}

pub struct ContextHandoffCommitResult {
    pub session: SessionRecord,
    pub context_handoff: SessionContextHandoff,
    pub item: Value,
    pub event_seq: i64,
    pub provider_changed: bool,
    pub account_changed: bool,
    pub previous_provider: String,
    pub previous_account_id: Option<String>,
}

fn normalize_opt_str(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

fn hops_match_target(
    provider_a: &str,
    model_a: Option<&str>,
    account_a: Option<&str>,
    provider_b: &str,
    model_b: Option<&str>,
    account_b: Option<&str>,
) -> bool {
    let pa = normalize_session_provider_id(provider_a).unwrap_or_else(|| provider_a.to_string());
    let pb = normalize_session_provider_id(provider_b).unwrap_or_else(|| provider_b.to_string());
    pa == pb
        && normalize_opt_str(model_a) == normalize_opt_str(model_b)
        && normalize_opt_str(account_a) == normalize_opt_str(account_b)
}

fn format_hop_badge(hop: &ContextHandoffHop) -> String {
    let mut parts = vec![hop.provider.clone()];
    if let Some(model) = hop.model.as_deref().filter(|s| !s.trim().is_empty()) {
        parts.push(model.to_string());
    }
    if let Some(label) = hop
        .account_display_name
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        parts.push(label.to_string());
    }
    format!("[{}]", parts.join(" · "))
}

pub fn format_context_handoff_divider_message(
    sources: &[ContextHandoffHop],
    target: &ContextHandoffHop,
) -> String {
    let joined = sources
        .iter()
        .map(format_hop_badge)
        .collect::<Vec<_>>()
        .join(", ");
    format!("⇄ 컨텍스트 인계 {joined} → {}", format_hop_badge(target))
}

pub fn redact_context_handoff_for_non_owner(handoff: &mut SessionContextHandoff) {
    for hop in &mut handoff.sources {
        hop.account_display_name = None;
    }
    handoff.target.account_display_name = None;
}

pub fn redact_context_handoff_value_for_non_owner(value: &mut Value) {
    if let Ok(mut parsed) = serde_json::from_value::<SessionContextHandoff>(value.clone()) {
        redact_context_handoff_for_non_owner(&mut parsed);
        if let Ok(next) = serde_json::to_value(parsed) {
            *value = next;
        }
    }
}

pub fn redact_context_handoff_item_for_non_owner(item: &mut Value) {
    if item.get("kind").and_then(Value::as_str) != Some("notice")
        || item.get("code").and_then(Value::as_str) != Some(CONTEXT_HANDOFF_NOTICE_CODE)
    {
        return;
    }
    let Some(data) = item.get_mut("data").and_then(Value::as_object_mut) else {
        return;
    };
    let sources_val = data.get("sources").cloned();
    let target_val = data.get("target").cloned();
    let (Some(sources_raw), Some(target_raw)) = (sources_val, target_val) else {
        return;
    };
    let (Ok(mut sources), Ok(mut target)) = (
        serde_json::from_value::<Vec<ContextHandoffHop>>(sources_raw),
        serde_json::from_value::<ContextHandoffHop>(target_raw),
    ) else {
        return;
    };
    for hop in &mut sources {
        hop.account_display_name = None;
    }
    target.account_display_name = None;
    let message = format_context_handoff_divider_message(&sources, &target);
    if let Ok(s_val) = serde_json::to_value(&sources) {
        data.insert("sources".to_string(), s_val);
    }
    if let Ok(t_val) = serde_json::to_value(&target) {
        data.insert("target".to_string(), t_val);
    }
    if let Some(obj) = item.as_object_mut() {
        obj.insert("message".to_string(), Value::String(message));
    }
}

fn context_handoff_note_flag_key(session_id: &str) -> String {
    format!("{CONTEXT_HANDOFF_NOTE_FLAG_PREFIX}{session_id}")
}

fn read_latest_handoff_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<Option<SessionContextHandoff>, DbError> {
    let row: Option<(i64, String, String, String)> = conn
        .query_row(
            "SELECT seq_index, sources_json, target_json, created_at
             FROM session_context_handoffs
             WHERE session_id = ?1
             ORDER BY seq_index DESC
             LIMIT 1",
            [session_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let Some((seq_index, sources_raw, target_raw, created_at)) = row else {
        return Ok(None);
    };
    let sources: Vec<ContextHandoffHop> = serde_json::from_str(&sources_raw)?;
    let target: ContextHandoffHop = serde_json::from_str(&target_raw)?;
    Ok(Some(SessionContextHandoff {
        seq_index,
        sources,
        target,
        updated_at: created_at,
    }))
}

pub fn read_account_display_fields_on_conn(
    conn: &Connection,
    account_id: &str,
) -> Result<Option<(Option<String>, Option<String>, i64)>, DbError> {
    let trimmed = account_id.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let row = conn
        .query_row(
            "SELECT display_alias, label, default_display_number
             FROM provider_accounts
             WHERE id = ?1
             LIMIT 1",
            [trimmed],
            |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, i64>(2).unwrap_or(1).max(1),
                ))
            },
        )
        .optional()?;
    Ok(row)
}

pub fn check_target_account_ready_on_conn(
    conn: &Connection,
    account_id: &str,
    target_provider: &str,
) -> Result<(), DbError> {
    let row: Option<(String, i64, Option<String>)> = conn
        .query_row(
            "SELECT provider_kind, enabled, archived_at
             FROM provider_accounts
             WHERE id = ?1
             LIMIT 1",
            [account_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((provider_kind, enabled, archived_at)) = row else {
        return Err(DbError::NotFound {
            code: "provider_account_not_found",
            message: format!("No provider account {account_id}"),
        });
    };
    let acc_provider = normalize_session_provider_id(&provider_kind)
        .unwrap_or_else(|| provider_kind.trim().to_ascii_lowercase());
    let req_provider = normalize_session_provider_id(target_provider)
        .unwrap_or_else(|| target_provider.trim().to_ascii_lowercase());
    if acc_provider != req_provider {
        return Err(DbError::InvalidInput {
            code: "account_provider_mismatch",
            message: "Selected account does not belong to the target provider".to_string(),
        });
    }
    if archived_at.is_some() || enabled == 0 {
        return Err(DbError::Conflict {
            code: "account_unavailable",
            message: "Selected account is disabled or archived".to_string(),
        });
    }
    Ok(())
}

fn bump_session_account_version_on_tx(tx: &Connection, session_id: &str) -> Result<(), DbError> {
    let has_versions_table: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'session_account_versions')",
        [],
        |r| r.get(0),
    )?;
    if !has_versions_table {
        return Ok(());
    }
    let current_version = tx
        .query_row(
            "SELECT version FROM session_account_versions WHERE session_id = ?1",
            params![session_id],
            |r| r.get::<_, i64>(0),
        )
        .optional()?
        .unwrap_or(1)
        .max(1);
    let next_version = current_version.saturating_add(1).max(2);
    tx.execute(
        "INSERT INTO session_account_versions (session_id, version)
         VALUES (?1, ?2)
         ON CONFLICT(session_id) DO UPDATE SET version = excluded.version",
        params![session_id, next_version],
    )?;
    Ok(())
}

fn resolve_root_thread_id_on_tx(
    tx: &Connection,
    current: &SessionRecord,
) -> Result<String, DbError> {
    if let Some(root) = current
        .root_thread_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Ok(root.to_string());
    }
    let found: Option<String> = tx
        .query_row(
            "SELECT id FROM threads
             WHERE session_id = ?1 AND parent_thread_id IS NULL
             ORDER BY rowid ASC
             LIMIT 1",
            [&current.id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(found.unwrap_or_else(|| current.id.clone()))
}

impl DeskDb {
    pub fn read_account_display_fields(
        &self,
        account_id: &str,
    ) -> Result<Option<(Option<String>, Option<String>, i64)>, DbError> {
        self.with_read_conn(|conn| read_account_display_fields_on_conn(conn, account_id))
    }

    pub fn get_session_context_handoff(
        &self,
        session_id: &str,
    ) -> Result<Option<SessionContextHandoff>, DbError> {
        self.with_read_conn(|conn| read_latest_handoff_on_conn(conn, session_id))
    }

    pub fn load_session_context_handoffs_map(
        &self,
        session_ids: &[String],
    ) -> Result<HashMap<String, SessionContextHandoff>, DbError> {
        if session_ids.is_empty() {
            return Ok(HashMap::new());
        }
        self.with_read_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT h.session_id, h.seq_index, h.sources_json, h.target_json, h.created_at
                 FROM session_context_handoffs h
                 JOIN (
                   SELECT session_id, MAX(seq_index) AS max_seq
                   FROM session_context_handoffs
                   GROUP BY session_id
                 ) latest
                 ON latest.session_id = h.session_id AND latest.max_seq = h.seq_index",
            )?;
            let mut map = HashMap::new();
            let wanted: HashSet<&str> = session_ids.iter().map(String::as_str).collect();
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                ))
            })?;
            for row in rows {
                let (sid, seq_index, sources_raw, target_raw, created_at) = row?;
                if !wanted.contains(sid.as_str()) {
                    continue;
                }
                let Ok(sources) = serde_json::from_str::<Vec<ContextHandoffHop>>(&sources_raw)
                else {
                    continue;
                };
                let Ok(target) = serde_json::from_str::<ContextHandoffHop>(&target_raw) else {
                    continue;
                };
                map.insert(
                    sid,
                    SessionContextHandoff {
                        seq_index,
                        sources,
                        target,
                        updated_at: created_at,
                    },
                );
            }
            Ok(map)
        })
    }

    pub fn take_pending_context_handoff_note_if_matches(
        &self,
        session_id: &str,
        expected: &str,
    ) -> Result<bool, DbError> {
        let key = context_handoff_note_flag_key(session_id);
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let value: Option<String> = tx
                    .query_row(
                        "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
                        [&key],
                        |r| r.get(0),
                    )
                    .optional()?;
                if value.as_deref().map(str::trim) == Some(expected.trim()) {
                    let deleted = tx.execute("DELETE FROM desk_flags WHERE key = ?1", [&key])?;
                    return Ok(deleted > 0);
                }
                Ok(false)
            })
        })
    }

    pub fn read_pending_context_handoff_note(
        &self,
        session_id: &str,
    ) -> Result<Option<String>, DbError> {
        let key = context_handoff_note_flag_key(session_id);
        self.with_read_conn(|conn| {
            let value: Option<String> = conn
                .query_row(
                    "SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1",
                    [&key],
                    |r| r.get(0),
                )
                .optional()?;
            Ok(value
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty()))
        })
    }

    pub fn enrich_session_value_context_handoff(
        &self,
        session_id: &str,
        value: &mut Value,
        is_owner: bool,
    ) -> Result<(), DbError> {
        if let Some(obj) = value.as_object_mut()
            && let Some(mut handoff) = self.get_session_context_handoff(session_id)?
        {
            if !is_owner {
                redact_context_handoff_for_non_owner(&mut handoff);
            }
            obj.insert("contextHandoff".to_string(), serde_json::to_value(handoff)?);
        }
        Ok(())
    }

    pub fn enrich_sessions_array_context_handoff(
        &self,
        sessions_value: &mut Value,
        is_owner: bool,
    ) -> Result<(), DbError> {
        let Some(arr) = sessions_value.as_array_mut() else {
            return Ok(());
        };
        let ids: Vec<String> = arr
            .iter()
            .filter_map(|v| v.get("id").and_then(Value::as_str).map(ToString::to_string))
            .collect();
        let map = self.load_session_context_handoffs_map(&ids)?;
        if map.is_empty() {
            return Ok(());
        }
        for entry in arr {
            let Some(obj) = entry.as_object_mut() else {
                continue;
            };
            let Some(id) = obj.get("id").and_then(Value::as_str) else {
                continue;
            };
            if let Some(handoff) = map.get(id) {
                let mut h = handoff.clone();
                if !is_owner {
                    redact_context_handoff_for_non_owner(&mut h);
                }
                obj.insert("contextHandoff".to_string(), serde_json::to_value(h)?);
            }
        }
        Ok(())
    }

    pub fn check_context_handoff_target_ready(
        &self,
        session_id: &str,
        target_provider: &str,
        target_model: Option<&str>,
        target_account_id: Option<&str>,
    ) -> Result<(), DbError> {
        self.with_read_conn(|conn| {
            let current = get_session_on_conn(conn, session_id)?;
            current.validate_wire_role()?;
            let current_provider = normalize_session_provider_id(&current.provider)
                .unwrap_or_else(|| current.provider.clone());
            let target_provider_norm =
                normalize_session_provider_id(target_provider).ok_or_else(|| {
                    DbError::InvalidInput {
                        code: "unknown_provider",
                        message: format!("Provider {target_provider} is not available"),
                    }
                })?;
            if hops_match_target(
                &current_provider,
                current.model.as_deref(),
                current.account_id.as_deref(),
                &target_provider_norm,
                target_model,
                target_account_id,
            ) {
                return Err(DbError::InvalidInput {
                    code: "handoff_no_change",
                    message: "Target provider, model, and account match the current session"
                        .to_string(),
                });
            }
            if let Some(aid) = normalize_opt_str(target_account_id) {
                check_target_account_ready_on_conn(conn, &aid, &target_provider_norm)?;
            }
            Ok(())
        })
    }

    pub fn commit_session_context_handoff(
        &self,
        input: ContextHandoffCommitInput<'_>,
        check_target: impl FnOnce(
            &SessionRecord,
            &str,
            Option<&str>,
            Option<&str>,
        ) -> Result<(), DbError>,
    ) -> Result<ContextHandoffCommitResult, DbError> {
        let sid = input.session_id.to_string();
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let _ = ensure_session_mutable(tx, &sid)?;
                let current = get_session_on_conn(tx, &sid)?;
                current.validate_wire_role()?;
                if let Some(pid) = current
                    .project_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let project_archived: Option<Option<String>> = tx
                        .query_row(
                            "SELECT archived_at FROM projects WHERE id = ?1 LIMIT 1",
                            [pid],
                            |r| r.get(0),
                        )
                        .optional()?;
                    if project_archived.flatten().is_some() {
                        return Err(DbError::Conflict {
                            code: "project_archived",
                            message: "The project is archived".to_string(),
                        });
                    }
                }
                let has_active_turn: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM turns WHERE session_id = ?1 AND status IN ('queued', 'starting', 'running', 'waiting'))",
                    [&sid],
                    |r| r.get(0),
                )?;
                if matches!(
                    current.status.as_str(),
                    "queued" | "starting" | "running" | "waiting"
                ) || has_active_turn
                {
                    return Err(DbError::Conflict {
                        code: "turn_running",
                        message: "Wait for the running or waiting turn to finish first"
                            .to_string(),
                    });
                }
                if crate::models::is_read_only_chat(current.forked_from.as_ref()) {
                    return Err(DbError::Conflict {
                        code: "session_read_only",
                        message: "Review and side chats are read-only".to_string(),
                    });
                }
                if current.is_af_bound() {
                    return Err(DbError::Conflict {
                        code: "af_session_unsupported",
                        message: "Session is managed by af run and cannot switch context directly"
                            .to_string(),
                    });
                }
                let current_provider = normalize_session_provider_id(&current.provider)
                    .unwrap_or_else(|| current.provider.clone());
                let target_provider = normalize_session_provider_id(input.target_provider)
                    .ok_or_else(|| DbError::InvalidInput {
                        code: "unknown_provider",
                        message: format!("Provider {} is not available", input.target_provider),
                    })?;
                let target_model = normalize_opt_str(input.target_model);
                let target_account_id = normalize_opt_str(input.target_account_id);
                let current_model = normalize_opt_str(current.model.as_deref());
                let current_account_id = normalize_opt_str(current.account_id.as_deref());

                if hops_match_target(
                    &current_provider,
                    current_model.as_deref(),
                    current_account_id.as_deref(),
                    &target_provider,
                    target_model.as_deref(),
                    target_account_id.as_deref(),
                ) {
                    return Err(DbError::InvalidInput {
                        code: "handoff_no_change",
                        message:
                            "Target provider, model, and account match the current session"
                                .to_string(),
                    });
                }

                let provider_changed = target_provider != current_provider;
                let account_changed = target_account_id != current_account_id;
                let clear_resume = provider_changed || account_changed;

                if (provider_changed || account_changed)
                    && let Some(data_dir) = input.allow_mobile_switch_check
                    && !crate::settings::read_mobile_allow_conversation_account_switch_from_dir(
                        data_dir,
                    )
                {
                    return Err(DbError::Forbidden {
                        code: "mobile_account_switch_forbidden",
                        message:
                            "Mobile conversation account switching was disabled before commit"
                                .to_string(),
                    });
                }

                if let Some(ref aid) = target_account_id {
                    check_target_account_ready_on_conn(tx, aid, &target_provider)?;
                }
                if let Some(pre) = input.pre_commit_check {
                    pre()?;
                }
                check_target(
                    &current,
                    &target_provider,
                    target_model.as_deref(),
                    target_account_id.as_deref(),
                )?;

                let current_hop = ContextHandoffHop {
                    provider: current_provider.clone(),
                    model: current_model.clone(),
                    account_id: current_account_id.clone(),
                    account_display_name: normalize_opt_str(input.current_account_display_name),
                    switched_at: if current.created_at.trim().is_empty() {
                        now.clone()
                    } else {
                        current.created_at.clone()
                    },
                };
                let (seq_index, sources) = match read_latest_handoff_on_conn(tx, &sid)? {
                    None => (1_i64, vec![current_hop]),
                    Some(prev) => {
                        let mut next_sources = prev.sources;
                        if hops_match_target(
                            &prev.target.provider,
                            prev.target.model.as_deref(),
                            prev.target.account_id.as_deref(),
                            &current_hop.provider,
                            current_hop.model.as_deref(),
                            current_hop.account_id.as_deref(),
                        ) {
                            next_sources.push(prev.target);
                        } else {
                            let mut drift_hop = current_hop;
                            drift_hop.switched_at = now.clone();
                            next_sources.push(prev.target);
                            next_sources.push(drift_hop);
                        }
                        (prev.seq_index + 1, next_sources)
                    }
                };
                let target_hop = ContextHandoffHop {
                    provider: target_provider.clone(),
                    model: target_model.clone(),
                    account_id: target_account_id.clone(),
                    account_display_name: normalize_opt_str(input.target_account_display_name),
                    switched_at: now.clone(),
                };
                let next_effort = match input.effort {
                    TurnEffortPatch::Set(v) => normalize_opt_str(Some(&v)),
                    TurnEffortPatch::Clear => None,
                    TurnEffortPatch::Unchanged => current.effort.clone(),
                };
                let next_service_tier = if input.clear_service_tier {
                    None
                } else {
                    current.service_tier.clone()
                };
                let meta = crate::settings::with_model_selection_explicit_meta(
                    current.start_meta.as_ref(),
                    true,
                );
                let start_meta = Some(serde_json::to_string(&meta)?);

                tx.execute(
                    "UPDATE sessions
                     SET provider = ?2, account_id = ?3, model = ?4, effort = ?5,
                         service_tier = ?6, start_meta = ?7,
                         resume_token = CASE WHEN ?8 != 0 THEN NULL ELSE resume_token END,
                         updated_at = ?9
                     WHERE id = ?1",
                    params![
                        sid,
                        target_provider,
                        target_account_id,
                        target_model,
                        next_effort,
                        next_service_tier,
                        start_meta,
                        i64::from(clear_resume),
                        now
                    ],
                )?;

                if clear_resume {
                    let anchor_key = format!("session_resume_anchor:{sid}");
                    let account_key = format!("session_resume_account:{sid}");
                    let agy_identity_key = format!("agy_session_identity:{sid}");
                    let pm_iso_key = pm_delegation_isolation_flag_key(&sid);
                    let reseed_key = format!("session_account_reseed:{sid}");
                    tx.execute(
                        "DELETE FROM desk_flags WHERE key IN (?1, ?2, ?3, ?4)",
                        params![anchor_key, account_key, agy_identity_key, pm_iso_key],
                    )?;
                    if !provider_changed {
                        forget_session_login_on_conn(tx, &sid, &target_provider)?;
                    }
                    tx.execute(
                        "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, 'pending', ?2)
                         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                        params![reseed_key, now],
                    )?;
                }
                if account_changed || provider_changed {
                    bump_session_account_version_on_tx(tx, &sid)?;
                }

                let note_key = context_handoff_note_flag_key(&sid);
                let note_clean = normalize_opt_str(input.note);
                if let Some(ref note_text) = note_clean {
                    tx.execute(
                        "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3)
                         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                        params![note_key, note_text, now],
                    )?;
                } else {
                    tx.execute("DELETE FROM desk_flags WHERE key = ?1", [&note_key])?;
                }

                let root_thread_id = resolve_root_thread_id_on_tx(tx, &current)?;
                let latest_root_turn: Option<String> = tx
                    .query_row(
                        "SELECT id FROM turns WHERE session_id = ?1 AND thread_id = ?2 ORDER BY rowid DESC LIMIT 1",
                        params![sid, root_thread_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                let turn_id = latest_root_turn
                    .clone()
                    .unwrap_or_else(|| format!("{CONTEXT_HANDOFF_TURN_PREFIX}{seq_index}"));
                tx.execute(
                    "INSERT OR IGNORE INTO threads (session_id, id, created_at) VALUES (?1, ?2, ?3)",
                    params![sid, root_thread_id, now],
                )?;

                let next_pos: i64 = tx.query_row(
                    "SELECT COALESCE(MAX(position), 0) + 1 FROM items WHERE session_id = ?1",
                    [&sid],
                    |r| r.get(0),
                )?;
                let item_id = format!("chnd-{}", new_uuid());
                let message = format_context_handoff_divider_message(&sources, &target_hop);
                let mut data = json!({
                    "seqIndex": seq_index,
                    "sources": sources,
                    "target": target_hop,
                });
                if let Some(ref note_text) = note_clean {
                    data["note"] = Value::String(note_text.clone());
                }
                let item_json = json!({
                    "id": item_id,
                    "kind": "notice",
                    "status": "completed",
                    "level": "info",
                    "code": CONTEXT_HANDOFF_NOTICE_CODE,
                    "message": message,
                    "data": data,
                });
                let item_raw = serde_json::to_string(&item_json)?;
                tx.execute(
                    "INSERT INTO items
                     (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, 'notice', 'completed', ?6, ?7, ?7)",
                    params![sid, item_id, root_thread_id, turn_id, next_pos, item_raw, now],
                )?;
                sync_item_search_by_id_on_conn(tx, &sid, &item_id)?;

                let sources_raw = serde_json::to_string(&sources)?;
                let target_raw = serde_json::to_string(&target_hop)?;
                tx.execute(
                    "INSERT INTO session_context_handoffs
                     (session_id, turn_id, item_id, seq_index, sources_json, target_json, note, summary_hash, created_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, ?8)",
                    params![
                        sid,
                        latest_root_turn.as_deref(),
                        item_id,
                        seq_index,
                        sources_raw,
                        target_raw,
                        note_clean,
                        now
                    ],
                )?;

                let context_handoff = SessionContextHandoff {
                    seq_index,
                    sources,
                    target: target_hop,
                    updated_at: now,
                };
                let updated = get_session_on_conn(tx, &sid)?;
                let mut updated_val = serialize_session_record_value(&updated)?;
                if let Some(obj) = updated_val.as_object_mut() {
                    obj.insert(
                        "contextHandoff".to_string(),
                        serde_json::to_value(&context_handoff)?,
                    );
                }
                append_event_on_conn(
                    tx,
                    Some(&sid),
                    "agent.item.completed",
                    &json!({
                        "type": "item.completed",
                        "sessionId": sid,
                        "threadId": root_thread_id,
                        "turnId": turn_id,
                        "item": item_json,
                    }),
                )?;
                let event_seq = append_event_on_conn(
                    tx,
                    Some(&sid),
                    "session.updated",
                    &json!({ "session": updated_val }),
                )?;
                Ok(ContextHandoffCommitResult {
                    session: updated,
                    context_handoff,
                    item: item_json,
                    event_seq,
                    provider_changed,
                    account_changed,
                    previous_provider: current_provider,
                    previous_account_id: current_account_id,
                })
            })
        })
    }
}
