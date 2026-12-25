use std::fs;
use std::path::Path;
use std::sync::Arc;

use af_desk_db::human_checks::{
    AppendHumanCheckResultInput, AppendHumanCheckResultOutcome, HUMAN_CHECK_DISPATCH_GRACE_MS,
    HumanCheckItemRecord, HumanCheckRequestRecord, HumanCheckResultRecord, HumanCheckStateRecord,
    NewHumanCheckItem, StoreHumanCheckListOutcome,
};
use af_desk_db::models::SessionRecord;
use af_desk_db::write_sessions::RegisterArtifactParams;
use af_desk_db::{DbError, DeskDb};
use http::StatusCode;
use serde_json::{Value, json};

use crate::chat_attachments::{
    AttachmentError, PendingUploads, is_vision_safe_image_mime, relative_attachment_path,
    resolve_contained_attachment_file, sha256_hex_file, stage_session_uploads,
};
use crate::event_hub::{Batch4State, sync_db_events_and_notify};
use crate::human_checks::ask::ParsedHumanCheckItem;
use crate::routes_batch1::run_db;
use crate::routes_batch3::derived_sessions::{
    git_resolve_commit, git_top_level, session_workdir, snapshot_tree,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceCodeState {
    pub commit_sha: Option<String>,
    pub code_state: Option<String>,
}

pub struct StoreError {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: &'static str,
}

impl StoreError {
    fn from_attachment(err: AttachmentError) -> Self {
        let message = match err.code {
            "too_many_attachments" => "사진은 최대 4장까지 첨부할 수 있어요",
            "attachment_too_large" => "사진 한 장은 8MiB, 합계는 12MiB 이하여야 해요",
            "unsupported_attachment_type" => "직접 확인 결과에는 사진만 첨부할 수 있어요",
            _ => "첨부 사진을 확인하지 못했어요",
        };
        Self {
            status: err.status,
            code: err.code,
            message,
        }
    }
}

pub async fn read_workspace_code_state(session: &SessionRecord) -> WorkspaceCodeState {
    let workdir = session_workdir(session);
    if let Ok(top) = git_top_level(&workdir).await
        && let (Some(commit), Some(tree)) = (
            git_resolve_commit(&top, "HEAD").await,
            snapshot_tree(&top, &session.id).await.ok(),
        )
    {
        return WorkspaceCodeState {
            commit_sha: Some(commit),
            code_state: Some(tree),
        };
    }
    WorkspaceCodeState {
        commit_sha: None,
        code_state: None,
    }
}

pub fn compute_stale(saved: Option<&str>, current: Option<&str>) -> Option<bool> {
    let (saved, current) = (saved?, current?);
    Some(saved != current)
}

pub fn format_request_json(req: &HumanCheckRequestRecord) -> Value {
    json!({
        "requestId": req.request_id, "status": req.status.as_str(), "reason": req.reason,
        "listId": req.list_id, "checkId": req.check_id,
        "createdAt": req.created_at, "updatedAt": req.updated_at, "completedAt": req.completed_at,
    })
}

pub fn format_result_json(r: &HumanCheckResultRecord, current_code_state: Option<&str>) -> Value {
    json!({
        "id": r.id, "result": r.result.as_str(), "note": r.note,
        "attachmentIds": r.attachment_ids, "commitSha": r.commit_sha, "codeState": r.code_state,
        "approvedBy": r.approved_by, "approvedByKind": r.approved_by_kind.as_str(),
        "createdAt": r.created_at, "stale": compute_stale(r.code_state.as_deref(), current_code_state),
    })
}

pub fn format_state_json(
    session_id: &str,
    code: &WorkspaceCodeState,
    state: &HumanCheckStateRecord,
) -> Value {
    let cur = code.code_state.as_deref();
    let lists: Vec<Value> =
        state
            .lists
            .iter()
            .map(|list| {
                let items: Vec<Value> = list.items.iter().map(|v| json!({
            "id": v.item.id, "position": v.item.position, "question": v.item.question,
            "how": v.item.how, "device": v.item.device, "createdAt": v.item.created_at,
            "result": v.result.as_ref().map(|r| format_result_json(r, cur)),
        })).collect();
                json!({
                    "listId": list.list_id, "listSeq": list.list_seq, "createdAt": list.created_at,
                    "counts": list.counts, "items": items,
                })
            })
            .collect();
    json!({
        "sessionId": session_id, "commitSha": code.commit_sha, "codeState": code.code_state,
        "lastRequest": state.last_request.as_ref().map(format_request_json),
        "counts": state.lists.first().map(|l| l.counts).unwrap_or_default(),
        "lists": lists, "isRunDoneTruth": false,
    })
}

pub async fn find_waiting_request_for_turn(
    db: &Arc<DeskDb>,
    session_id: &str,
    turn_id: &str,
) -> Result<Option<String>, DbError> {
    let (sid, tid) = (session_id.to_string(), turn_id.to_string());
    run_db(db, move |db| {
        Ok(db
            .find_waiting_human_check_list_request_by_turn(&sid, &tid)?
            .map(|r| r.id))
    })
    .await
}

pub async fn save_list_and_notify(
    db: &Arc<DeskDb>,
    realtime: &Arc<Batch4State>,
    session_id: &str,
    request_row_id: &str,
    items: &[ParsedHumanCheckItem],
) -> Result<bool, DbError> {
    let db_items: Vec<NewHumanCheckItem> = items
        .iter()
        .map(|i| NewHumanCheckItem {
            question: i.question.clone(),
            how: i.how.clone(),
            device: i.device.clone(),
        })
        .collect();
    let (sid, rid) = (session_id.to_string(), request_row_id.to_string());
    let outcome = run_db(db, move |db| {
        db.store_human_check_list(&sid, &rid, &db_items)
    })
    .await?;
    let stored = matches!(outcome, StoreHumanCheckListOutcome::Stored { .. });
    if stored {
        sync_db_events_and_notify(db, realtime).await;
    }
    Ok(stored)
}

pub async fn fail_request_and_notify(
    db: &Arc<DeskDb>,
    realtime: &Arc<Batch4State>,
    session_id: &str,
    request_row_id: &str,
    reason: &str,
) -> Result<bool, DbError> {
    let (sid, rid, reason) = (
        session_id.to_string(),
        request_row_id.to_string(),
        reason.to_string(),
    );
    let update = run_db(db, move |db| {
        db.fail_human_check_request(&sid, &rid, &reason)
    })
    .await?;
    if update.event_seq.is_some() {
        sync_db_events_and_notify(db, realtime).await;
    }
    Ok(update.changed)
}

pub async fn sweep_waiting_and_notify(
    db: &Arc<DeskDb>,
    realtime: &Arc<Batch4State>,
    session_id: &str,
) -> Result<(), DbError> {
    let sid = session_id.to_string();
    let seq = run_db(db, move |db| {
        db.sweep_waiting_human_check_requests(&sid, HUMAN_CHECK_DISPATCH_GRACE_MS)
    })
    .await?;
    if seq.is_some() {
        sync_db_events_and_notify(db, realtime).await;
    }
    Ok(())
}

pub async fn stage_photo_uploads(
    data_dir: &Path,
    session_id: &str,
    raw_attachments: Option<&Value>,
) -> Result<(PendingUploads, Vec<String>), StoreError> {
    let Some(raw_val) = raw_attachments.filter(|v| !v.is_null()) else {
        return Ok((PendingUploads::default(), Vec::new()));
    };
    let Some(items) = raw_val.as_array() else {
        return Err(StoreError {
            status: StatusCode::BAD_REQUEST,
            code: "invalid_human_check_result",
            message: "첨부 사진은 배열 형식이어야 해요",
        });
    };
    if items.is_empty() {
        return Ok((PendingUploads::default(), Vec::new()));
    }
    let body = json!({ "attachments": items });
    let (dir, sid) = (data_dir.to_path_buf(), session_id.to_string());
    let (_, pending) =
        tokio::task::spawn_blocking(move || stage_session_uploads(&dir, &sid, &body))
            .await
            .map_err(|_| StoreError {
                status: StatusCode::INTERNAL_SERVER_ERROR,
                code: "attachment_storage_failed",
                message: "첨부 사진을 저장하는 중 문제가 생겼어요",
            })?
            .map_err(StoreError::from_attachment)?;
    if pending.files().len() != items.len() {
        return Err(StoreError {
            status: StatusCode::BAD_REQUEST,
            code: "invalid_human_check_result",
            message: "사진은 새로 올려서 첨부해 주세요",
        });
    }
    if pending
        .files()
        .iter()
        .any(|f| !f.is_image || !is_vision_safe_image_mime(&f.mime_type))
    {
        return Err(StoreError {
            status: StatusCode::UNSUPPORTED_MEDIA_TYPE,
            code: "unsupported_attachment_type",
            message: "직접 확인 결과에는 사진만 첨부할 수 있어요",
        });
    }
    let ids = pending.files().iter().map(|f| f.id.clone()).collect();
    Ok((pending, ids))
}

pub fn persist_result_and_artifacts(
    db: &DeskDb,
    data_dir: &Path,
    project_id: Option<&str>,
    mut pending: PendingUploads,
    input: &AppendHumanCheckResultInput<'_>,
) -> Result<AppendHumanCheckResultOutcome, DbError> {
    db.ensure_session_writable(input.session_id)?;
    db.get_human_check_item(input.session_id, input.check_id)?;
    if pending.has_uploads() {
        pending.publish()?;
    }
    let mut owned = Vec::with_capacity(pending.files().len());
    for att in pending.files() {
        let rel = relative_attachment_path(data_dir, &att.path).ok_or_else(|| {
            DbError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "invalid human check attachment path",
            ))
        })?;
        let size = i64::try_from(att.size_bytes).map_err(|_| {
            DbError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "human check attachment size overflow",
            ))
        })?;
        owned.push((
            att.id.clone(),
            att.name.clone(),
            att.mime_type.clone(),
            rel,
            size,
            sha256_hex_file(&att.path),
        ));
    }
    let params: Vec<RegisterArtifactParams<'_>> = owned
        .iter()
        .map(|(id, name, mime, rel, size, sha)| RegisterArtifactParams {
            id,
            kind: "image",
            name,
            media_type: mime,
            rel_path: rel,
            size_bytes: *size,
            sha256: sha.as_deref(),
            project_id,
            session_id: Some(input.session_id),
        })
        .collect();
    let outcome = db.append_human_check_result_with_artifacts(input, &params)?;
    let _ = pending.finish();
    Ok(outcome)
}

pub fn build_ask_fix_attachments_json(
    db: &DeskDb,
    data_dir: &Path,
    session_id: &str,
    ids: &[String],
) -> Vec<Value> {
    ids.iter().filter_map(|aid| {
        let art = db.get_artifact(aid).ok()?;
        if art.session_id.as_deref() != Some(session_id) || art.kind != "image" || !is_vision_safe_image_mime(&art.media_type) {
            return None;
        }
        let path = resolve_contained_attachment_file(data_dir, &data_dir.join(&art.path))?;
        let size_bytes = fs::metadata(&path).map(|m| m.len()).unwrap_or_else(|_| u64::try_from(art.size_bytes).unwrap_or(0));
        Some(json!({
            "id": art.id, "type": "image", "kind": "image", "name": art.name,
            "mimeType": art.media_type, "mediaType": art.media_type, "sizeBytes": size_bytes,
            "path": path.to_string_lossy(), "source": { "type": "artifact", "artifactId": art.id },
        }))
    }).collect()
}

pub fn format_ask_fix_prompt(
    check: &HumanCheckItemRecord,
    result: &HumanCheckResultRecord,
    photos: usize,
) -> String {
    let mut lines = vec![
        "직접 확인에서 다르게 나온 항목을 고쳐 주세요.".to_string(),
        format!("- 볼 것: {}", check.question),
    ];
    for (label, value) in [
        ("해 볼 것", check.how.as_deref()),
        ("적은 글", result.note.as_deref()),
        ("확인한 커밋", result.commit_sha.as_deref()),
        (
            "코드 상태",
            result
                .commit_sha
                .is_none()
                .then_some(result.code_state.as_deref())
                .flatten(),
        ),
    ] {
        if let Some(text) = value.filter(|s| !s.trim().is_empty()) {
            lines.push(format!("- {label}: {text}"));
        }
    }
    if photos > 0 {
        lines.push(format!("- 첨부 사진: {photos}장"));
    }
    lines.join("\n")
}
