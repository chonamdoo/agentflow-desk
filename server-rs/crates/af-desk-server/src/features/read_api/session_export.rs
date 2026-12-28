use std::collections::BTreeMap;

use af_desk_db::models::{ItemRecord, SessionRecord, SessionWireRole, ThreadRecord, TurnRecord};
use af_desk_db::write::now_iso;
use af_redact::redact_sensitive_text_untruncated;
use serde_json::{Map, Value, json};

fn slugify_title(raw: &str) -> String {
    let mut slug = String::new();
    let mut last_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash && !slug.is_empty() {
            slug.push('-');
            last_dash = true;
        }
        if slug.len() >= 60 {
            break;
        }
    }
    let trimmed = slug.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "session".to_string()
    } else {
        trimmed
    }
}

fn redact_json_value(value: Value) -> Value {
    match value {
        Value::String(s) => Value::String(redact_sensitive_text_untruncated(&s)),
        Value::Array(arr) => Value::Array(arr.into_iter().map(redact_json_value).collect()),
        Value::Object(obj) => {
            let mut out = Map::new();
            for (k, v) in obj {
                out.insert(k, redact_json_value(v));
            }
            Value::Object(out)
        }
        other => other,
    }
}

fn sanitize_item_for_json(record: &ItemRecord) -> Option<Value> {
    let kind = record
        .item
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or("item");
    if kind == "reasoning" {
        return None;
    }
    let mut obj = record.item.as_object().cloned().unwrap_or_default();
    if kind == "tool_call" {
        obj.remove("output");
        obj.remove("diff");
        obj.remove("rawOutput");
    }
    let redacted = redact_json_value(Value::Object(obj));
    Some(json!({
        "threadId": record.thread_id,
        "turnId": record.turn_id,
        "position": record.position,
        "kind": kind,
        "createdAt": record.created_at,
        "updatedAt": record.updated_at,
        "item": redacted,
    }))
}

fn format_item_markdown(item: &Value) -> Option<String> {
    let kind = item.get("kind").and_then(Value::as_str).unwrap_or("item");
    match kind {
        "user_message" => {
            let text = item
                .get("input")
                .and_then(|v| v.get("text"))
                .or_else(|| item.get("text"))
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())?;
            Some(format!("**User**\n\n{text}"))
        }
        "assistant_message" => {
            let text = item
                .get("text")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())?;
            Some(format!("**Agent**\n\n{text}"))
        }
        "plan" => {
            let text = item
                .get("text")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())?;
            Some(format!("### Plan\n\n{text}"))
        }
        "tool_call" => {
            let name = item
                .get("title")
                .or_else(|| item.get("toolName"))
                .or_else(|| item.get("name"))
                .and_then(Value::as_str)
                .unwrap_or("tool");
            let status = item
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("completed");
            Some(format!("- Tool `{name}` ({status})"))
        }
        "subagent" => {
            let label = item
                .get("label")
                .or_else(|| item.get("purpose"))
                .and_then(Value::as_str)
                .unwrap_or("subagent");
            let status = item
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("completed");
            Some(format!("- Subagent `{label}` ({status})"))
        }
        "user_question" => {
            let prompt = item
                .get("questions")
                .and_then(Value::as_array)
                .and_then(|arr| arr.first())
                .and_then(|q| q.get("question"))
                .and_then(Value::as_str)
                .or_else(|| item.get("text").and_then(Value::as_str))
                .filter(|s| !s.trim().is_empty())?;
            Some(format!("### Question\n\n{prompt}"))
        }
        "reasoning" => None,
        _ => {
            let text = item
                .get("text")
                .or_else(|| item.get("input").and_then(|v| v.get("text")))
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())?;
            Some(format!("### {kind}\n\n{text}"))
        }
    }
}

pub fn build_session_export_payload(
    session: &SessionRecord,
    threads: &[ThreadRecord],
    turns: &[TurnRecord],
    items: &[ItemRecord],
) -> Value {
    let exported_at = now_iso();
    let date_prefix = exported_at.get(..10).unwrap_or("export");
    let raw_title = session.title.as_deref().unwrap_or(&session.purpose);
    let base_slug = if raw_title.trim().is_empty() {
        format!("session-{}", session.id)
    } else {
        slugify_title(raw_title)
    };
    let file_name = format!("{base_slug}-{date_prefix}.md");
    let json_file_name = format!("{base_slug}-{date_prefix}.json");

    let mut items_by_turn: BTreeMap<&str, Vec<&ItemRecord>> = BTreeMap::new();
    let mut orphan_items: Vec<&ItemRecord> = Vec::new();
    let turn_ids: std::collections::BTreeSet<&str> = turns.iter().map(|t| t.id.as_str()).collect();
    for item in items {
        if turn_ids.contains(item.turn_id.as_str()) {
            items_by_turn
                .entry(item.turn_id.as_str())
                .or_default()
                .push(item);
        } else {
            orphan_items.push(item);
        }
    }
    for group in items_by_turn.values_mut() {
        group.sort_by_key(|it| it.position);
    }
    orphan_items.sort_by_key(|it| it.position);

    let wire_role = session
        .wire_role()
        .map(SessionWireRole::as_str)
        .unwrap_or(&session.role);
    let mut md = format!("# {raw_title}\n\n");
    md.push_str(&format!(
        "- Session: `{}`\n- Role: `{}`\n- Provider: `{}`\n",
        session.id, wire_role, session.provider
    ));
    if let Some(model) = session.model.as_deref().filter(|s| !s.is_empty()) {
        md.push_str(&format!("- Model: `{model}`\n"));
    }
    if let Some(branch) = session.branch.as_deref().filter(|s| !s.is_empty()) {
        md.push_str(&format!("- Branch: `{branch}`\n"));
    }
    md.push_str(&format!("- Turns: {}\n\n---\n\n", turns.len()));

    let mut turn_json_entries: Vec<Value> = Vec::with_capacity(turns.len());
    for (idx, turn) in turns.iter().enumerate() {
        let turn_items = items_by_turn
            .get(turn.id.as_str())
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let mut md_blocks = Vec::new();
        let mut json_items = Vec::new();
        for item in turn_items {
            if let Some(block) = format_item_markdown(&item.item) {
                md_blocks.push(block);
            }
            if let Some(sanitized) = sanitize_item_for_json(item) {
                json_items.push(sanitized);
            }
        }
        if !md_blocks.is_empty() {
            md.push_str(&format!(
                "## Turn {} ({})\n\n{}\n\n",
                idx + 1,
                turn.status,
                md_blocks.join("\n\n")
            ));
        }
        turn_json_entries.push(json!({
            "id": turn.id,
            "threadId": turn.thread_id,
            "status": turn.status,
            "startedAt": turn.started_at,
            "completedAt": turn.completed_at,
            "items": json_items,
        }));
    }

    let mut orphan_json_items = Vec::new();
    for item in orphan_items {
        if let Some(block) = format_item_markdown(&item.item) {
            md.push_str(&format!("{block}\n\n"));
        }
        if let Some(sanitized) = sanitize_item_for_json(item) {
            orphan_json_items.push(sanitized);
        }
    }

    let redacted_md = redact_sensitive_text_untruncated(md.trim_end());
    let thread_entries: Vec<Value> = threads
        .iter()
        .map(|th| {
            redact_json_value(json!({
                "id": th.id,
                "parentThreadId": th.parent_thread_id,
                "parentItemId": th.parent_item_id,
                "title": th.title,
                "agentType": th.agent_type,
                "createdAt": th.created_at,
            }))
        })
        .collect();

    let mut session_meta = json!({
        "id": session.id,
        "title": session.title,
        "purpose": session.purpose,
        "role": wire_role,
        "provider": session.provider,
        "model": session.model,
        "projectId": session.project_id,
        "branch": session.branch,
        "status": session.status,
        "rootThreadId": session.root_thread_id,
        "createdAt": session.created_at,
        "updatedAt": session.updated_at,
    });
    if let Some(eff) = session.effective_autonomy.as_deref()
        && let Some(obj) = session_meta.as_object_mut()
    {
        obj.insert(
            "effectiveAutonomy".to_string(),
            Value::String(eff.to_string()),
        );
    }
    let session_meta = redact_json_value(session_meta);

    let mut json_doc = json!({
        "schemaVersion": 1,
        "exportedAt": exported_at,
        "session": session_meta,
        "threads": thread_entries,
        "turns": turn_json_entries,
    });
    if !orphan_json_items.is_empty()
        && let Some(obj) = json_doc.as_object_mut()
    {
        obj.insert("items".to_string(), Value::Array(orphan_json_items));
    }

    json!({
        "fileName": file_name,
        "markdown": format!("{redacted_md}\n"),
        "jsonFileName": json_file_name,
        "json": json_doc,
    })
}

#[cfg(test)]
mod tests {
    use af_desk_db::models::{ItemRecord, SessionRecord, ThreadRecord, TurnRecord};
    use serde_json::json;

    use super::build_session_export_payload;

    fn sample_session() -> SessionRecord {
        SessionRecord {
            id: "sess-1".to_string(),
            project_id: Some("proj-1".to_string()),
            role: "agent".to_string(),
            parent_session_id: None,
            started_by: json!({ "kind": "user" }),
            purpose: "Fix export flow".to_string(),
            work_key: "work:sess-1".to_string(),
            scope: json!({}),
            progress: None,
            title: Some("Thread Export Test".to_string()),
            provider: "claude".to_string(),
            account_id: None,
            model: Some("claude-sonnet-4-5".to_string()),
            effort: None,
            service_tier: None,
            autonomy: "supervised".to_string(),
            effective_autonomy: None,
            plan_mode: false,
            checks: None,
            status: "idle".to_string(),
            cwd: "/tmp/repo".to_string(),
            worktree_path: None,
            branch: Some("feat/export".to_string()),
            base_branch: Some("main".to_string()),
            issue: None,
            pr: None,
            resume_token: None,
            runner_id: None,
            automation_run_id: None,
            root_thread_id: Some("th-1".to_string()),
            created_at: "2026-12-08T00:00:00Z".to_string(),
            updated_at: "2026-12-08T00:05:00Z".to_string(),
            ended_at: None,
            archived_at: None,
            pinned_at: None,
            worktree_removed_at: None,
            forked_from: None,
            af_run: None,
            af_task: None,
            af_attempt: None,
            result: None,
            start_error: None,
            mcp_servers: None,
            af_run_compat: None,
            af_scope: None,
            session_mode: None,
            lens: None,
            start_meta: None,
        }
    }

    #[test]
    fn builds_full_markdown_and_json_with_redaction() {
        let session = sample_session();
        let threads = vec![ThreadRecord {
            session_id: "sess-1".to_string(),
            id: "th-1".to_string(),
            parent_thread_id: None,
            parent_item_id: None,
            title: None,
            agent_type: None,
            created_at: "2026-12-08T00:00:00Z".to_string(),
        }];
        let turns = vec![TurnRecord {
            session_id: "sess-1".to_string(),
            id: "turn-1".to_string(),
            thread_id: "th-1".to_string(),
            status: "completed".to_string(),
            started_at: "2026-12-08T00:00:00Z".to_string(),
            completed_at: Some("2026-12-08T00:01:00Z".to_string()),
            error: None,
            fork_point: None,
            kind: None,
            stop_reason: None,
        }];
        let secret_tok = format!("{}{}", "sk-ant-api03-", "secret_value_1234567890abcdef");
        let items = vec![
            ItemRecord {
                session_id: "sess-1".to_string(),
                thread_id: "th-1".to_string(),
                turn_id: "turn-1".to_string(),
                position: 0,
                item: json!({
                    "kind": "user_message",
                    "input": { "text": format!("Check key {secret_tok}") }
                }),
                created_at: "2026-12-08T00:00:01Z".to_string(),
                updated_at: "2026-12-08T00:00:01Z".to_string(),
            },
            ItemRecord {
                session_id: "sess-1".to_string(),
                thread_id: "th-1".to_string(),
                turn_id: "turn-1".to_string(),
                position: 1,
                item: json!({
                    "kind": "reasoning",
                    "text": "internal reasoning omitted"
                }),
                created_at: "2026-12-08T00:00:02Z".to_string(),
                updated_at: "2026-12-08T00:00:02Z".to_string(),
            },
            ItemRecord {
                session_id: "sess-1".to_string(),
                thread_id: "th-1".to_string(),
                turn_id: "turn-1".to_string(),
                position: 2,
                item: json!({
                    "kind": "tool_call",
                    "title": "Read file",
                    "status": "completed",
                    "output": { "text": "giant raw output" }
                }),
                created_at: "2026-12-08T00:00:03Z".to_string(),
                updated_at: "2026-12-08T00:00:03Z".to_string(),
            },
            ItemRecord {
                session_id: "sess-1".to_string(),
                thread_id: "th-1".to_string(),
                turn_id: "turn-1".to_string(),
                position: 3,
                item: json!({
                    "kind": "assistant_message",
                    "text": "Exported safely."
                }),
                created_at: "2026-12-08T00:00:04Z".to_string(),
                updated_at: "2026-12-08T00:00:04Z".to_string(),
            },
        ];

        let payload = build_session_export_payload(&session, &threads, &turns, &items);
        let file_name = payload["fileName"].as_str().unwrap();
        let json_file_name = payload["jsonFileName"].as_str().unwrap();
        assert!(file_name.starts_with("thread-export-test-"));
        assert!(file_name.ends_with(".md"));
        assert!(json_file_name.ends_with(".json"));

        let md = payload["markdown"].as_str().unwrap();
        assert!(md.contains("# Thread Export Test"));
        assert!(md.contains("## Turn 1 (completed)"));
        assert!(md.contains("Tool `Read file` (completed)"));
        assert!(md.contains("Exported safely."));
        assert!(!md.contains(&secret_tok));
        assert!(!md.contains("internal reasoning omitted"));
        assert!(!md.contains("giant raw output"));

        let json_turns = payload["json"]["turns"].as_array().unwrap();
        assert_eq!(json_turns.len(), 1);
        let json_items = json_turns[0]["items"].as_array().unwrap();
        assert_eq!(json_items.len(), 3);
        let serialized_json = serde_json::to_string(&payload["json"]).unwrap();
        assert!(!serialized_json.contains(&secret_tok));
        assert!(!serialized_json.contains("giant raw output"));
    }
}
