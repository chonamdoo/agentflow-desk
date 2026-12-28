use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use af_desk_db::bot_policy::DecisionEffect;
use af_desk_db::write::{new_uuid, sha256_lower_hex};
use af_redact::{SecretVerdict, inspect_chat_markdown_for_persistence};
use bytes::Bytes;
use http::StatusCode;
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use crate::batch1_context::db_error_response;
use crate::event_hub::sync_db_events_and_notify;
use crate::features::read_api::registry::Registry;
use crate::http_primitives::run_db;
use crate::routes_batch3::Batch3Context;
use crate::routes_wave0::json_response_opts;

const MAX_DOC_DRAFT_SOURCE_BYTES: usize = 512 * 1024;
const MAX_DOC_DRAFT_ARTIFACT_BYTES: usize = MAX_DOC_DRAFT_SOURCE_BYTES + 256 * 1024;
const STALE_DOC_DRAFT_SWEEP_PAGE_SIZE: usize = 100;

fn open_doc_drafts_root_no_follow(
    data_dir: &Path,
    create_if_missing: bool,
) -> Result<af_skill_bundle::fs_no_follow::PinnedDirHandle, &'static str> {
    let (data_handle, _) =
        af_skill_bundle::fs_no_follow::PinnedDirHandle::open_trusted_root(data_dir)
            .map_err(|_| "draft_dir_invalid")?;
    if create_if_missing {
        data_handle
            .create_or_open_child_dir_no_follow("doc-drafts")
            .map_err(|_| "draft_dir_create_failed")
    } else {
        data_handle
            .open_child_dir_no_follow("doc-drafts")
            .map_err(|_| "draft_root_unreadable")
    }
}

fn read_doc_draft_artifact_no_follow_with_identity(
    data_dir: &Path,
    draft_filename: &str,
    max_bytes: usize,
) -> Result<
    (
        Vec<u8>,
        crate::project_materials::ProjectFileIdentity,
        af_skill_bundle::fs_no_follow::DirIdentity,
    ),
    &'static str,
> {
    if safe_doc_draft_filename(draft_filename).is_none() {
        return Err("invalid_draft_filename");
    }
    let root_handle = open_doc_drafts_root_no_follow(data_dir, false)?;
    let root_id = root_handle
        .identity()
        .map_err(|_| "draft_root_unreadable")?;
    let (file, meta) = root_handle
        .open_child_regular_file_no_follow(draft_filename)
        .map_err(|_| "draft_unreadable")?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err("not_regular_file");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() != 1 {
            return Err("hardlink_rejected");
        }
    }
    let limit = max_bytes as u64;
    if meta.len() > limit {
        return Err("too_large");
    }
    #[cfg(unix)]
    let file_id = {
        use std::os::unix::fs::MetadataExt;
        crate::project_materials::ProjectFileIdentity {
            dev: meta.dev(),
            ino: meta.ino(),
            len: meta.len(),
        }
    };
    #[cfg(not(unix))]
    let file_id = crate::project_materials::ProjectFileIdentity {
        dev: 0,
        ino: 0,
        len: meta.len(),
    };
    let bytes = af_skill_bundle::fs_no_follow::read_bounded(file, limit, Path::new(draft_filename))
        .map_err(|_| "draft_unreadable")?;
    Ok((bytes, file_id, root_id))
}

fn write_doc_draft_artifact_guarded(
    data_dir: &Path,
    draft_filename: &str,
    bytes: &[u8],
) -> Result<(PathBuf, TempDraftGuard), &'static str> {
    if safe_doc_draft_filename(draft_filename).is_none() {
        return Err("invalid_draft_filename");
    }
    let root_handle = open_doc_drafts_root_no_follow(data_dir, true)?;
    let mut file = root_handle
        .create_child_regular_file_new_no_follow(draft_filename)
        .map_err(|_| "draft_write_failed")?;
    let guard = TempDraftGuard::new(data_dir.to_path_buf(), Some(draft_filename.to_string()));
    if std::io::Write::write_all(&mut file, bytes).is_err() || file.sync_all().is_err() {
        drop(guard);
        return Err("draft_write_failed");
    }
    Ok((data_dir.join("doc-drafts").join(draft_filename), guard))
}

#[cfg(test)]
fn write_doc_draft_artifact_new(
    data_dir: &Path,
    draft_filename: &str,
    bytes: &[u8],
) -> Result<PathBuf, &'static str> {
    let (path, mut guard) = write_doc_draft_artifact_guarded(data_dir, draft_filename, bytes)?;
    guard.disarm();
    Ok(path)
}

struct TempDraftGuard {
    data_dir: PathBuf,
    filename: Option<String>,
}

impl TempDraftGuard {
    fn new(data_dir: PathBuf, filename: Option<String>) -> Self {
        Self { data_dir, filename }
    }

    fn disarm(&mut self) {
        self.filename = None;
    }
}

impl Drop for TempDraftGuard {
    fn drop(&mut self) {
        if let Some(filename) = self.filename.take() {
            remove_doc_draft_artifact_best_effort(&self.data_dir, &filename);
        }
    }
}

async fn cleanup_terminal_doc_draft_if_confirmed(
    db: &Arc<af_desk_db::DeskDb>,
    data_dir: &Path,
    draft: &af_desk_db::write_bots::DocumentDraftResult,
) {
    if !matches!(draft.status.as_str(), "rejected" | "expired" | "cancelled") {
        return;
    }
    let Some(draft_rel) = draft.draft_rel_path.clone() else {
        return;
    };
    let did = draft.deliverable_id.clone();
    if matches!(
        run_db(db, move |db| db.expire_and_check_doc_draft_terminal(&did)).await,
        Ok(true)
    ) {
        let data_dir = data_dir.to_path_buf();
        let _ = tokio::task::spawn_blocking(move || {
            remove_doc_draft_artifact_best_effort(&data_dir, &draft_rel);
        })
        .await;
    }
}

pub(super) fn remove_doc_draft_artifact_best_effort(data_dir: &Path, draft_rel_path: &str) {
    let Some(filename) = safe_doc_draft_filename(draft_rel_path) else {
        return;
    };
    let Some(filename_str) = filename.to_str() else {
        return;
    };
    let Ok(root_handle) = open_doc_drafts_root_no_follow(data_dir, false) else {
        return;
    };
    let _ = root_handle.unlink_child_regular_file_no_follow(filename_str);
}

async fn sweep_stale_doc_draft_artifacts_max_pages(
    db: &Arc<af_desk_db::DeskDb>,
    data_dir: &Path,
    page_size: usize,
    max_pages: Option<usize>,
) -> usize {
    let mut expire_pages = 0usize;
    loop {
        if let Some(cap) = max_pages
            && expire_pages >= cap
        {
            break;
        }
        let Ok(expired) = run_db(db, move |db| db.expire_stale_pending_doc_drafts(page_size)).await
        else {
            break;
        };
        expire_pages += 1;
        if expired < page_size {
            break;
        }
    }

    let mut cursor: Option<String> = None;
    let mut attempted = 0usize;
    let mut pages = 0usize;
    loop {
        if let Some(cap) = max_pages
            && pages >= cap
        {
            break;
        }
        let after = cursor.clone();
        let Ok(page) = run_db(db, move |db| {
            db.list_stale_doc_draft_rel_paths_page(after.as_deref(), page_size)
        })
        .await
        else {
            break;
        };
        pages += 1;
        if !page.rel_paths.is_empty() {
            attempted += page.rel_paths.len();
            let data_dir_buf = data_dir.to_path_buf();
            let paths = page.rel_paths;
            let _ = tokio::task::spawn_blocking(move || {
                let Ok(root_handle) = open_doc_drafts_root_no_follow(&data_dir_buf, false) else {
                    return;
                };
                for rel in paths {
                    let Some(filename) = safe_doc_draft_filename(&rel) else {
                        continue;
                    };
                    let Some(filename_str) = filename.to_str() else {
                        continue;
                    };
                    let _ = root_handle.unlink_child_regular_file_no_follow(filename_str);
                }
            })
            .await;
        }
        match page.next_cursor {
            Some(next) if cursor.as_deref().is_none_or(|prev| next.as_str() > prev) => {
                cursor = Some(next);
            }
            _ => break,
        }
    }
    attempted
}

#[cfg(test)]
pub(super) async fn sweep_stale_doc_draft_artifacts_with_page_size(
    db: &Arc<af_desk_db::DeskDb>,
    data_dir: &Path,
    page_size: usize,
) -> usize {
    sweep_stale_doc_draft_artifacts_max_pages(db, data_dir, page_size, None).await
}

pub(super) async fn sweep_stale_doc_draft_artifacts_request_budget(
    db: &Arc<af_desk_db::DeskDb>,
    data_dir: &Path,
) {
    let _ = sweep_stale_doc_draft_artifacts_max_pages(
        db,
        data_dir,
        STALE_DOC_DRAFT_SWEEP_PAGE_SIZE,
        Some(1),
    )
    .await;
}

pub async fn sweep_stale_doc_draft_artifacts_best_effort(
    db: &Arc<af_desk_db::DeskDb>,
    data_dir: &Path,
) {
    let _ = sweep_stale_doc_draft_artifacts_max_pages(
        db,
        data_dir,
        STALE_DOC_DRAFT_SWEEP_PAGE_SIZE,
        None,
    )
    .await;
}

fn safe_doc_draft_filename(raw: &str) -> Option<&Path> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.contains(['/', '\\']) || trimmed.contains("..") {
        return None;
    }
    let path = Path::new(trimmed);
    let mut comps = path.components();
    match (comps.next(), comps.next()) {
        (Some(Component::Normal(_)), None) => Some(path),
        _ => None,
    }
}

fn render_doc_draft_markdown(
    operation: &str,
    project_id: &str,
    source_rel_path: &str,
    source_version: &str,
    task: &str,
    source_text: &str,
) -> String {
    if operation == "review" {
        format!(
            "# Document Review (review)\n\n- composition: doc-stage1\n- projectId: {project_id}\n- source: {source_rel_path}\n- sourceVersion: {source_version}\n- reviewFocus: {task}\n\n## Review Checklist\n\n- Verify clarity, structure, and completeness against the requested focus.\n- Check factual consistency and open questions without modifying the original file.\n\n## Source Excerpt\n\n{source_text}\n"
        )
    } else {
        format!(
            "# Document Draft (write)\n\n- composition: doc-stage1\n- projectId: {project_id}\n- source: {source_rel_path}\n- sourceVersion: {source_version}\n- requestedChange: {task}\n\n## Draft Proposal\n\n{source_text}\n"
        )
    }
}

fn doc_draft_status_and_body(
    res: &af_desk_db::write_bots::DocumentDraftResult,
) -> (StatusCode, Value) {
    if res.status == "invalid" {
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            json!({
                "botRunId": res.bot_run_id,
                "deliverableId": res.deliverable_id,
                "approvalId": Value::Null,
                "status": res.status,
            }),
        )
    } else {
        (
            StatusCode::ACCEPTED,
            json!({
                "botRunId": res.bot_run_id,
                "deliverableId": res.deliverable_id,
                "approvalId": res.approval_id,
                "status": res.status,
            }),
        )
    }
}

pub(super) async fn handle_bot_document_draft(
    bot_id: &str,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    if ctx.actor == "anonymous" || ctx.actor.starts_with("mobile:readonly") {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "forbidden",
            "Document draft requests require a writable authenticated actor.",
        );
    }
    let body = match ctx.parse_json_or_empty() {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let req_str = |key: &str| {
        body.get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
    };
    let (
        Some(raw_project_id),
        Some(conversation_id),
        Some(client_message_id),
        Some(composition),
        Some(operation),
        Some(document_id),
        Some(task),
    ) = (
        req_str("projectId"),
        req_str("conversationId"),
        req_str("clientMessageId"),
        req_str("composition"),
        req_str("operation"),
        req_str("documentId"),
        req_str("task"),
    )
    else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "projectId, conversationId, clientMessageId, composition, operation, documentId, and task are required",
        );
    };
    if composition != af_desk_db::write_bots::DOC_DRAFT_COMPOSITION {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "composition must be 'doc-stage1'",
        );
    }
    if operation != "write" && operation != "review" {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "operation must be 'write' or 'review'",
        );
    }
    let bid_policy = bot_id.to_string();
    let host_mode = ctx.host_state.current_mode();
    let scope = crate::routes_batch3::request_read_scope(ctx);
    let pid_resolve = raw_project_id.clone();
    let preflight = match run_db(ctx.db, move |db| {
        let aliases = Registry::aliases(db)?;
        let mut resolved_project_id = pid_resolve;
        aliases.storage_id(&mut resolved_project_id);
        let allowed = scope.allows(Some(&resolved_project_id), &aliases);
        let bot_paused = crate::policy_shadow::is_bot_scope_paused(db, &bid_policy);
        let stop_res = crate::policy_shadow::enforce_stop_policy(db, host_mode, bot_paused, false);
        Ok((resolved_project_id, allowed, stop_res))
    })
    .await
    {
        Ok(res) => res,
        Err(err) => return db_error_response(err, &b1),
    };
    let (project_id, allowed, stop_res) = preflight;
    if !allowed {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "project_forbidden",
            "This session is not permitted to access this project.",
        );
    }
    if let Err(reason) = stop_res {
        return crate::policy_shadow::stop_deny_http_response(reason, ctx.csp_host, ctx.skip_csp);
    }

    let bid_lookup = bot_id.to_string();
    let cid_lookup = conversation_id.clone();
    let cmid_lookup = client_message_id.clone();
    let pid_replay = project_id.clone();
    let scope_replay = crate::routes_batch3::request_read_scope(ctx);
    match run_db(ctx.db, move |db| {
        let existing =
            db.lookup_document_draft_by_idempotency(&bid_lookup, &cid_lookup, &cmid_lookup)?;
        if let Some(ref draft) = existing {
            if draft.project_id != pid_replay {
                return Err(af_desk_db::DbError::Conflict {
                    code: "idempotency_key_conflict",
                    message: "Document draft idempotency key already belongs to another project"
                        .to_string(),
                });
            }
            let aliases = Registry::aliases(db)?;
            if !scope_replay.allows(Some(&draft.project_id), &aliases) {
                return Err(af_desk_db::DbError::Forbidden {
                    code: "project_forbidden",
                    message: "This session is not permitted to access this project.".to_string(),
                });
            }
        }
        Ok(existing)
    })
    .await
    {
        Ok(Some(existing)) => {
            cleanup_terminal_doc_draft_if_confirmed(ctx.db, ctx.data_dir, &existing).await;
            sweep_stale_doc_draft_artifacts_request_budget(ctx.db, ctx.data_dir).await;
            let (status, payload) = doc_draft_status_and_body(&existing);
            return json_response_opts(status, &payload, ctx.csp_host, ctx.skip_csp);
        }
        Ok(None) => {}
        Err(err) => return db_error_response(err, &b1),
    }

    let bid_verify = bot_id.to_string();
    let pid_verify = project_id.clone();
    let cid_verify = conversation_id.clone();
    let target = match run_db(ctx.db, move |db| {
        db.verify_document_draft_target(&bid_verify, &pid_verify, &cid_verify)
    })
    .await
    {
        Ok(res) => res,
        Err(err) => return db_error_response(err, &b1),
    };
    let canonical_bot_id = target.canonical_bot_id;
    let project_path = target.project_path;
    let project_mode = target.project_mode;
    let code_scope_globs = target.code_scope_globs;

    let project_path_resolve = project_path.clone();
    let doc_resolve = document_id.clone();
    let source_rel_path = match tokio::task::spawn_blocking(move || {
        af_desk_db::models::resolve_real_project_relative_path(
            Path::new(&project_path_resolve),
            &doc_resolve,
        )
    })
    .await
    {
        Ok(Ok((_, rel))) => rel,
        Ok(Err(err)) => return db_error_response(err, &b1),
        Err(_) => {
            return ctx.err(
                StatusCode::INTERNAL_SERVER_ERROR,
                "document_unreadable",
                "Target document path resolution failed",
            );
        }
    };
    if let Err(err) = af_desk_db::write_bots::check_project_mode_allows_doc_draft_rel_path(
        project_mode,
        code_scope_globs.as_deref(),
        &source_rel_path,
    ) {
        return db_error_response(err, &b1);
    }

    let bid_action_policy = canonical_bot_id.clone();
    let rel_action_policy = source_rel_path.clone();
    let (read_decision, draft_decision, policy_epoch) = match run_db(ctx.db, move |db| {
        db.evaluate_document_draft_policy(&bid_action_policy, &rel_action_policy, false)
    })
    .await
    {
        Ok(triple) => triple,
        Err(err) => return db_error_response(err, &b1),
    };
    for decision in [&read_decision, &draft_decision] {
        if decision.effect == DecisionEffect::Deny {
            return ctx.err(
                StatusCode::FORBIDDEN,
                "policy_denied",
                &format!(
                    "Document draft blocked by bot policy ({}: {})",
                    decision.effective_class.as_str(),
                    decision.reason_code
                ),
            );
        }
        if decision.effect == DecisionEffect::Ask {
            return ctx.err(
                StatusCode::CONFLICT,
                "approval_required",
                &format!(
                    "Document draft requires bot policy approval ({}: {})",
                    decision.effective_class.as_str(),
                    decision.reason_code
                ),
            );
        }
    }

    let project_path_read = project_path.clone();
    let data_dir_read = ctx.data_dir.to_path_buf();
    let rel_read = source_rel_path.clone();
    let source_bytes = match tokio::task::spawn_blocking(move || {
        crate::project_materials::read_project_regular_file_no_follow(
            Path::new(&project_path_read),
            &data_dir_read,
            &rel_read,
            MAX_DOC_DRAFT_SOURCE_BYTES,
        )
    })
    .await
    {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(crate::project_materials::ProjectFileReadError::NotFound)) => {
            return ctx.err(
                StatusCode::NOT_FOUND,
                "document_not_found",
                "Target document does not exist",
            );
        }
        Ok(Err(crate::project_materials::ProjectFileReadError::TooLarge)) => {
            return ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "Target document exceeds maximum readable size",
            );
        }
        Ok(Err(crate::project_materials::ProjectFileReadError::NotRegularFile)) => {
            return ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "documentId must refer to a regular file inside the project",
            );
        }
        Ok(Err(crate::project_materials::ProjectFileReadError::PermissionDenied)) => {
            return ctx.err(
                StatusCode::FORBIDDEN,
                "path_escape",
                "Target document path is not permitted",
            );
        }
        Ok(Err(crate::project_materials::ProjectFileReadError::Unavailable)) | Err(_) => {
            return ctx.err(
                StatusCode::BAD_REQUEST,
                "document_unreadable",
                "Target document could not be read",
            );
        }
    };
    let source_sha256 = sha256_lower_hex(&source_bytes);
    let source_version = format!("sha256:{source_sha256}");
    let task_has_secret = inspect_chat_markdown_for_persistence(&task) != SecretVerdict::Clean;
    let source_text = String::from_utf8(source_bytes);
    let (draft_content, valid, validator_error, safe_task) = if task_has_secret {
        (
            None,
            false,
            Some("task_contains_secret".to_string()),
            "[redacted]".to_string(),
        )
    } else {
        match source_text {
            Ok(text) => {
                if inspect_chat_markdown_for_persistence(&text) != SecretVerdict::Clean {
                    (
                        None,
                        false,
                        Some("source_contains_secret".to_string()),
                        task.clone(),
                    )
                } else if text.trim().is_empty() {
                    (None, false, Some("source_empty".to_string()), task.clone())
                } else {
                    let rendered = render_doc_draft_markdown(
                        &operation,
                        &project_id,
                        &source_rel_path,
                        &source_version,
                        &task,
                        &text,
                    );
                    if rendered.len() > MAX_DOC_DRAFT_ARTIFACT_BYTES {
                        return ctx.err(
                            StatusCode::BAD_REQUEST,
                            "draft_too_large",
                            "Rendered document draft exceeds maximum allowed size",
                        );
                    }
                    if rendered.trim().is_empty() {
                        (None, false, Some("draft_empty".to_string()), task.clone())
                    } else if inspect_chat_markdown_for_persistence(&rendered)
                        != SecretVerdict::Clean
                    {
                        (
                            None,
                            false,
                            Some("draft_contains_secret".to_string()),
                            "[redacted]".to_string(),
                        )
                    } else {
                        (Some(rendered), true, None, task.clone())
                    }
                }
            }
            Err(_) => (
                None,
                false,
                Some("source_not_utf8".to_string()),
                task.clone(),
            ),
        }
    };

    enum CreateDraftError {
        DirCreateFailed,
        WriteFailed,
        Db(af_desk_db::DbError),
        Join,
    }
    let db_create = Arc::clone(ctx.db);
    let data_dir_create = ctx.data_dir.to_path_buf();
    let create_res = tokio::task::spawn_blocking(move || {
        let (draft_rel_path, draft_sha256, draft_byte_len, mut draft_guard) =
            if let Some(content) = draft_content {
                let draft_filename = format!("{}.draft.md", new_uuid());
                let draft_bytes = content.into_bytes();
                let sha = sha256_lower_hex(&draft_bytes);
                let len = draft_bytes.len() as i64;
                let guard = match write_doc_draft_artifact_guarded(
                    &data_dir_create,
                    &draft_filename,
                    &draft_bytes,
                ) {
                    Ok((_, guard)) => guard,
                    Err("draft_dir_create_failed") => {
                        return Err(CreateDraftError::DirCreateFailed);
                    }
                    Err(_) => return Err(CreateDraftError::WriteFailed),
                };
                (draft_filename, sha, len, guard)
            } else {
                (
                    String::new(),
                    String::new(),
                    0,
                    TempDraftGuard::new(data_dir_create, None),
                )
            };
        let created = db_create
            .create_document_draft(&af_desk_db::write_bots::CreateDocumentDraftInput {
                bot_id: &canonical_bot_id,
                project_id: &project_id,
                conversation_id: &conversation_id,
                client_message_id: &client_message_id,
                operation: &operation,
                document_id: &document_id,
                task: &safe_task,
                expected_project_path: &project_path,
                source_rel_path: &source_rel_path,
                source_sha256: &source_sha256,
                source_version: &source_version,
                draft_rel_path: &draft_rel_path,
                draft_sha256: &draft_sha256,
                draft_bytes: draft_byte_len,
                valid,
                validator_error: validator_error.as_deref(),
                expected_policy_epoch: policy_epoch,
            })
            .map_err(CreateDraftError::Db)?;
        if !created.idempotent_replay
            && !matches!(
                created.status.as_str(),
                "rejected" | "expired" | "cancelled"
            )
        {
            draft_guard.disarm();
        }
        Ok(created)
    })
    .await
    .unwrap_or(Err(CreateDraftError::Join));
    match create_res {
        Ok(created) => {
            if created.idempotent_replay {
                cleanup_terminal_doc_draft_if_confirmed(ctx.db, ctx.data_dir, &created).await;
            }
            sweep_stale_doc_draft_artifacts_request_budget(ctx.db, ctx.data_dir).await;
            sync_db_events_and_notify(ctx.db, ctx.realtime).await;
            let (status, payload) = doc_draft_status_and_body(&created);
            json_response_opts(status, &payload, ctx.csp_host, ctx.skip_csp)
        }
        Err(CreateDraftError::DirCreateFailed) => ctx.err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "draft_write_failed",
            "Failed to create doc-drafts storage directory",
        ),
        Err(CreateDraftError::WriteFailed | CreateDraftError::Join) => ctx.err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "draft_write_failed",
            "Failed to write draft file outside the original document",
        ),
        Err(CreateDraftError::Db(err)) => db_error_response(err, &b1),
    }
}

pub(super) fn guard_doc_draft_direct_approve(
    db: &af_desk_db::DeskDb,
    bot_id: &str,
    approval_id: &str,
    approver_is_owner: bool,
) -> Result<(), af_desk_db::DbError> {
    let is_signoff = db
        .is_signoff_or_doc_draft_approval(bot_id, approval_id)?
        .unwrap_or(false);
    if is_signoff && !approver_is_owner {
        return Err(af_desk_db::DbError::Forbidden {
            code: "owner_required",
            message: "Only the Nara owner can approve document draft approvals.".to_string(),
        });
    }
    if !approver_is_owner {
        return match db.lookup_document_draft_by_approval(bot_id, approval_id) {
            Ok(Some(_))
            | Err(af_desk_db::DbError::Conflict {
                code:
                    "document_draft_deliverable_missing"
                    | "document_draft_deliverable_mismatch"
                    | "document_draft_metadata_corrupted",
                ..
            }) => Err(af_desk_db::DbError::Forbidden {
                code: "owner_required",
                message: "Only the Nara owner can approve document draft approvals.".to_string(),
            }),
            Ok(None) => Ok(()),
            Err(err) => Err(err),
        };
    }
    if db
        .lookup_document_draft_by_approval(bot_id, approval_id)?
        .is_some()
        || is_signoff
    {
        return Err(af_desk_db::DbError::Conflict {
            code: "document_draft_requires_execute",
            message: "Document draft approvals must be sealed via /execute.".to_string(),
        });
    }
    Ok(())
}

pub(super) struct DocDraftExecuteRequest<'a> {
    pub(super) bot_id: &'a str,
    pub(super) approval_id: &'a str,
    pub(super) decision: &'a str,
    pub(super) run_id: Option<&'a str>,
    pub(super) step_id: Option<&'a str>,
    pub(super) expected_sha: Option<&'a str>,
    pub(super) expected_epoch: Option<i64>,
    pub(super) channel: Option<&'a str>,
    pub(super) actor: &'a str,
    pub(super) approver_is_owner: bool,
}

pub(super) enum DocDraftExecuteOutcome {
    NotDocDraft,
    Response(Response<Full<Bytes>>),
    ContinueWithCleanup(Option<String>),
}

pub(super) async fn try_handle_doc_draft_execute(
    req: DocDraftExecuteRequest<'_>,
    ctx: &Batch3Context<'_>,
) -> DocDraftExecuteOutcome {
    let b1 = ctx.as_batch1();
    let bid_for_doc = req.bot_id.to_string();
    let aid_for_doc = req.approval_id.trim().to_string();
    let doc_draft_meta = match run_db(ctx.db, move |db| {
        db.lookup_document_draft_by_approval(&bid_for_doc, &aid_for_doc)
    })
    .await
    {
        Ok(meta) => meta,
        Err(
            af_desk_db::DbError::Conflict {
                code: "approval_bot_mismatch",
                ..
            }
            | af_desk_db::DbError::NotFound {
                code: "approval_not_found",
                ..
            },
        ) => {
            return DocDraftExecuteOutcome::Response(ctx.err(
                StatusCode::NOT_FOUND,
                "approval_not_found",
                "Approval not found",
            ));
        }
        Err(
            err @ af_desk_db::DbError::Conflict {
                code:
                    "document_draft_deliverable_missing"
                    | "document_draft_deliverable_mismatch"
                    | "document_draft_metadata_corrupted",
                ..
            },
        ) => {
            if !req.approver_is_owner {
                return DocDraftExecuteOutcome::Response(ctx.err(
                    StatusCode::FORBIDDEN,
                    "owner_required",
                    "Only the Nara owner can decide document draft approvals.",
                ));
            }
            if req.decision != "approve" {
                return DocDraftExecuteOutcome::ContinueWithCleanup(None);
            }
            return DocDraftExecuteOutcome::Response(db_error_response(err, &b1));
        }
        Err(err) => return DocDraftExecuteOutcome::Response(db_error_response(err, &b1)),
    };
    let Some(meta) = doc_draft_meta else {
        return DocDraftExecuteOutcome::NotDocDraft;
    };
    if !req.approver_is_owner {
        return DocDraftExecuteOutcome::Response(ctx.err(
            StatusCode::FORBIDDEN,
            "owner_required",
            "Only the Nara owner can decide document draft approvals.",
        ));
    }
    let draft_rel_for_cleanup = meta.draft_rel_path.clone();
    if req.decision != "approve" {
        return DocDraftExecuteOutcome::ContinueWithCleanup(Some(draft_rel_for_cleanup));
    }
    if req
        .channel
        .is_some_and(|ch| ch.eq_ignore_ascii_case("email"))
    {
        return DocDraftExecuteOutcome::Response(ctx.err(
            StatusCode::FORBIDDEN,
            "email_approval_channel_forbidden",
            "Approvals over email channel are forbidden",
        ));
    }
    if meta.receipt_state != "VALIDATED" {
        if meta.receipt_state == "INVALID" {
            let data_dir_rm = ctx.data_dir.to_path_buf();
            let rel_rm = draft_rel_for_cleanup.clone();
            let _ = tokio::task::spawn_blocking(move || {
                remove_doc_draft_artifact_best_effort(&data_dir_rm, &rel_rm);
            })
            .await;
        }
        sweep_stale_doc_draft_artifacts_request_budget(ctx.db, ctx.data_dir).await;
        return DocDraftExecuteOutcome::Response(ctx.err(
            StatusCode::CONFLICT,
            "deliverable_not_validated",
            &format!(
                "Document draft deliverable is not VALIDATED (state={})",
                meta.receipt_state
            ),
        ));
    }
    let pid_lookup = meta.project_id.clone();
    let project = match run_db(ctx.db, move |db| db.get_project(&pid_lookup)).await {
        Ok(p) => p,
        Err(err) => return DocDraftExecuteOutcome::Response(db_error_response(err, &b1)),
    };
    if safe_doc_draft_filename(&meta.draft_rel_path).is_none() {
        return DocDraftExecuteOutcome::Response(ctx.err(
            StatusCode::CONFLICT,
            "draft_hash_mismatch",
            "Draft file reference is invalid",
        ));
    }
    let expected_project_path = project.path.clone();
    let project_path_fs = project.path.clone();
    let project_mode_fs = project.project_mode;
    let code_scope_globs_fs = project.code_scope_globs.clone();
    let source_rel_fs = meta.source_rel_path.clone();
    let draft_rel_fs = meta.draft_rel_path.clone();
    let data_dir_fs = ctx.data_dir.to_path_buf();
    enum ApprovalFsError {
        Db(af_desk_db::DbError),
        SourceDrift(&'static str),
        DraftMismatch(&'static str),
    }
    let verified_snapshot = tokio::task::spawn_blocking(move || {
        let (_, rel) = af_desk_db::models::resolve_real_project_relative_path(
            Path::new(&project_path_fs),
            &source_rel_fs,
        )
        .map_err(ApprovalFsError::Db)?;
        if let Err(err) = af_desk_db::write_bots::check_project_mode_allows_doc_draft_rel_path(
            project_mode_fs,
            code_scope_globs_fs.as_deref(),
            &rel,
        ) {
            return Err(ApprovalFsError::Db(err));
        }
        if rel != source_rel_fs {
            return Err(ApprovalFsError::SourceDrift(
                "Source document path changed after draft validation",
            ));
        }
        let (source_bytes, source_file_id, source_root_id) =
            crate::project_materials::read_project_regular_file_no_follow_with_identity(
                Path::new(&project_path_fs),
                &data_dir_fs,
                &rel,
                MAX_DOC_DRAFT_SOURCE_BYTES,
            )
            .map_err(|_| ApprovalFsError::SourceDrift("Source document is no longer readable"))?;
        let (draft_bytes, draft_file_id, draft_root_id) =
            read_doc_draft_artifact_no_follow_with_identity(
                &data_dir_fs,
                &draft_rel_fs,
                MAX_DOC_DRAFT_ARTIFACT_BYTES,
            )
            .map_err(|_| {
                ApprovalFsError::DraftMismatch(
                    "Draft file is missing, oversized, or escapes doc-drafts storage",
                )
            })?;
        Ok((
            sha256_lower_hex(&source_bytes),
            sha256_lower_hex(&draft_bytes),
            source_file_id,
            source_root_id,
            draft_file_id,
            draft_root_id,
        ))
    })
    .await;
    let (
        live_source_sha,
        live_draft_sha,
        source_file_id,
        source_root_id,
        draft_file_id,
        draft_root_id,
    ) = match verified_snapshot {
        Ok(Ok(snap)) => snap,
        Ok(Err(ApprovalFsError::Db(err))) => {
            return DocDraftExecuteOutcome::Response(db_error_response(err, &b1));
        }
        Ok(Err(ApprovalFsError::SourceDrift(msg))) => {
            return DocDraftExecuteOutcome::Response(ctx.err(
                StatusCode::CONFLICT,
                "source_version_drift",
                msg,
            ));
        }
        Ok(Err(ApprovalFsError::DraftMismatch(msg))) => {
            return DocDraftExecuteOutcome::Response(ctx.err(
                StatusCode::CONFLICT,
                "draft_hash_mismatch",
                msg,
            ));
        }
        Err(_) => {
            return DocDraftExecuteOutcome::Response(ctx.err(
                StatusCode::CONFLICT,
                "source_version_drift",
                "Document draft verification failed",
            ));
        }
    };
    let bot_id = req.bot_id.to_string();
    let approval_id = req.approval_id.trim().to_string();
    let run_id = req.run_id.map(ToString::to_string);
    let step_id = req.step_id.map(ToString::to_string);
    let expected_sha = req.expected_sha.map(ToString::to_string);
    let expected_epoch = req.expected_epoch;
    let channel = req.channel.map(ToString::to_string);
    let actor = req.actor.to_string();
    let caller_is_owner = req.approver_is_owner;
    let project_path_verify = expected_project_path.clone();
    let source_rel_verify = meta.source_rel_path.clone();
    let draft_rel_verify = meta.draft_rel_path.clone();
    let data_dir_verify = ctx.data_dir.to_path_buf();
    let seal_res = run_db(ctx.db, move |db| {
        let input = af_desk_db::write_bots::SealDocumentDraftInput {
            bot_id: &bot_id,
            approval_id: &approval_id,
            run_id: run_id.as_deref(),
            step_id: step_id.as_deref(),
            expected_payload_sha256: expected_sha.as_deref(),
            expected_policy_epoch: expected_epoch,
            channel: channel.as_deref(),
            actor: &actor,
            caller_is_owner,
            expected_project_path: &expected_project_path,
            verified_source_sha256: &live_source_sha,
            verified_draft_sha256: &live_draft_sha,
        };
        db.seal_document_draft_approval_with_verify(&input, || {
            let (_, rel) = af_desk_db::models::resolve_real_project_relative_path(
                Path::new(&project_path_verify),
                &source_rel_verify,
            )?;
            if rel != source_rel_verify {
                return Err(af_desk_db::DbError::Conflict {
                    code: "source_version_drift",
                    message: "Source document path changed during signoff".to_string(),
                });
            }
            let (re_src, re_src_id, re_src_root) =
                crate::project_materials::read_project_regular_file_no_follow_with_identity(
                    Path::new(&project_path_verify),
                    &data_dir_verify,
                    &rel,
                    MAX_DOC_DRAFT_SOURCE_BYTES,
                )
                .map_err(|_| af_desk_db::DbError::Conflict {
                    code: "source_version_drift",
                    message: "Source document changed during signoff".to_string(),
                })?;
            if re_src_root != source_root_id
                || re_src_id != source_file_id
                || sha256_lower_hex(&re_src) != live_source_sha
            {
                return Err(af_desk_db::DbError::Conflict {
                    code: "source_version_drift",
                    message: "Source document changed during signoff".to_string(),
                });
            }
            let (re_draft, re_draft_id, re_draft_root) =
                read_doc_draft_artifact_no_follow_with_identity(
                    &data_dir_verify,
                    &draft_rel_verify,
                    MAX_DOC_DRAFT_ARTIFACT_BYTES,
                )
                .map_err(|_| af_desk_db::DbError::Conflict {
                    code: "draft_hash_mismatch",
                    message: "Draft file changed during signoff".to_string(),
                })?;
            if re_draft_root != draft_root_id
                || re_draft_id != draft_file_id
                || sha256_lower_hex(&re_draft) != live_draft_sha
            {
                return Err(af_desk_db::DbError::Conflict {
                    code: "draft_hash_mismatch",
                    message: "Draft file changed during signoff".to_string(),
                });
            }
            Ok(())
        })
    })
    .await;
    if matches!(
        &seal_res,
        Err(af_desk_db::DbError::Conflict {
            code: "approval_expired" | "approval_epoch_mismatch",
            ..
        })
    ) {
        let data_dir_rm = ctx.data_dir.to_path_buf();
        let _ = tokio::task::spawn_blocking(move || {
            remove_doc_draft_artifact_best_effort(&data_dir_rm, &draft_rel_for_cleanup);
        })
        .await;
        sweep_stale_doc_draft_artifacts_request_budget(ctx.db, ctx.data_dir).await;
    }
    DocDraftExecuteOutcome::Response(match seal_res {
        Ok(v) => {
            sync_db_events_and_notify(ctx.db, ctx.realtime).await;
            json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp)
        }
        Err(
            af_desk_db::DbError::Conflict {
                code: "approval_bot_mismatch",
                ..
            }
            | af_desk_db::DbError::NotFound {
                code: "approval_not_found",
                ..
            },
        ) => ctx.err(
            StatusCode::NOT_FOUND,
            "approval_not_found",
            "Approval not found",
        ),
        Err(err) => db_error_response(err, &b1),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::IngressMode;
    use crate::batch2_state::Batch2State;
    use crate::config::HostMode;
    use crate::event_hub::Batch4State;
    use crate::model_discovery::ModelDiscoveryCache;
    use crate::routes_batch3::Batch3State;
    use crate::routes_wave0::HostRuntimeState;
    use http::Method;
    use http_body_util::BodyExt;
    use std::fs;

    #[tokio::test]
    async fn project_mode_document_drafts_and_mixed_scope_gating() {
        let dir = std::env::temp_dir().join(format!(
            "af-doc-drafts-test-{}",
            af_desk_db::write::new_uuid()
        ));
        let data_dir = dir.join("data");
        let general_dir = dir.join("general-notes");
        let mixed_dir = dir.join("mixed-repo");
        fs::create_dir_all(&data_dir).unwrap();
        fs::create_dir_all(&general_dir).unwrap();
        fs::create_dir_all(mixed_dir.join("src")).unwrap();
        fs::create_dir_all(mixed_dir.join("docs")).unwrap();
        let source_doc = general_dir.join("note.md");
        fs::write(&source_doc, "Initial planning document content.\n").unwrap();
        fs::write(general_dir.join("empty.md"), "   \n").unwrap();
        fs::write(mixed_dir.join("src/lib.rs"), "pub fn ok() {}\n").unwrap();
        fs::write(mixed_dir.join("docs/plan.md"), "Mixed planning doc.\n").unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(
                mixed_dir.join("src/lib.rs"),
                mixed_dir.join("docs/link-to-src.rs"),
            )
            .unwrap();
        }

        let db = Arc::new(
            af_desk_db::DeskDb::open(
                &data_dir.join("agentflow.db"),
                Some(&af_desk_db::test_support::migrations_dir()),
            )
            .unwrap(),
        );
        let (general_proj, _) = db
            .create_project(&json!({
                "id": "proj-general",
                "name": "General Notes",
                "path": general_dir,
                "projectMode": "general"
            }))
            .unwrap();
        let (mixed_proj, _) = db
            .create_project(&json!({
                "id": "proj-mixed",
                "name": "Mixed Repo",
                "path": mixed_dir,
                "projectMode": "mixed",
                "codeScopeGlobs": ["src/**"]
            }))
            .unwrap();
        db.create_bot(&json!({
            "botId": "bot-writer",
            "displayName": "Writer",
            "slug": "writer",
            "domain": "custom",
            "state": "active",
            "autonomyLevel": 1
        }))
        .unwrap();
        db.create_bot(&json!({
            "botId": "bot-other",
            "displayName": "Other",
            "slug": "other",
            "domain": "custom",
            "state": "active",
            "autonomyLevel": 1
        }))
        .unwrap();
        db.create_bot(&json!({
            "botId": "bot-l0",
            "displayName": "L0 Writer",
            "slug": "l0-writer",
            "domain": "custom",
            "state": "active",
            "autonomyLevel": 0
        }))
        .unwrap();
        db.create_bot(&json!({
            "botId": "bot-denied",
            "displayName": "Denied Writer",
            "slug": "denied-writer",
            "domain": "custom",
            "state": "active",
            "autonomyLevel": 1
        }))
        .unwrap();
        db.with_write_tx(|tx| {
            tx.execute(
                "INSERT INTO bot_guards (bot_id, guard, mode, tz) VALUES ('bot-denied', 'read_local', 'deny', 'UTC')",
                [],
            )?;
            tx.execute(
                "INSERT INTO bot_conversations (conversation_id, bot_id, title, created_at, updated_at) \
                 VALUES ('conv-unlinked', 'bot-writer', 'Unlinked', 0, 0)",
                [],
            )?;
            tx.execute(
                "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, title, provider, autonomy, status, cwd, created_at, updated_at) \
                 VALUES ('conv-gen', 'proj-general', 'agent', 'owner', 'general', 'k1', '{}', 'Gen', 'test-provider', 'supervised', 'idle', '/tmp', '2026-12-28T00:00:00Z', '2026-12-28T00:00:00Z')",
                [],
            )?;
            tx.execute(
                "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, title, provider, autonomy, status, cwd, created_at, updated_at) \
                 VALUES ('conv-mix', 'proj-mixed', 'agent', 'owner', 'general', 'k2', '{}', 'Mix', 'test-provider', 'supervised', 'idle', '/tmp', '2026-12-28T00:00:00Z', '2026-12-28T00:00:00Z')",
                [],
            )?;
            Ok(())
        })
        .unwrap();

        let model_discovery = ModelDiscoveryCache::new(None);
        let b2 = Arc::new(Batch2State::default());
        let b3 = Arc::new(Batch3State::default());
        let b4 = Arc::new(Batch4State::default());
        let host_state = HostRuntimeState::new(HostMode::Normal);
        let ingress = IngressMode::Local;
        let call = |method: Method, path: String, actor: &str, body_bytes: Vec<u8>| {
            let db = Arc::clone(&db);
            let b2 = Arc::clone(&b2);
            let b3 = Arc::clone(&b3);
            let b4 = Arc::clone(&b4);
            let data_dir = data_dir.clone();
            let model_discovery = &model_discovery;
            let host_state = &host_state;
            let ingress = &ingress;
            let actor = actor.to_string();
            Box::pin(async move {
                let ctx = Batch3Context {
                    model_discovery,
                    db: &db,
                    b2: &b2,
                    state: &b3,
                    realtime: &b4,
                    data_dir: &data_dir,
                    host_state,
                    ingress_mode: ingress,
                    actor: &actor,
                    install_token: "tok",
                    version: "0.1.0",
                    port: 0,
                    csp_host: None,
                    skip_csp: true,
                    bearer_token: None,
                    raw_query: None,
                    body: &body_bytes,
                };
                let resp = match crate::routes_batch3::bots_platform::handle(&method, &path, &ctx)
                    .await
                {
                    Some(r) => r,
                    None => crate::routes_batch3::bot_approvals::try_handle(&method, &path, &ctx)
                        .await
                        .expect("route matched"),
                };
                let status = resp.status();
                let bytes = resp.into_body().collect().await.unwrap().to_bytes();
                let val: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
                (status, val)
            })
        };

        let (st, val) = call(
            Method::POST,
            "/bots/bot-writer/delegate-af".to_string(),
            "desktop_owner:local-human",
            json!({
                "projectId": general_proj.id,
                "composition": "doc-stage1",
                "task": "Try to delegate on general project"
            })
            .to_string()
            .into_bytes(),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{val}");
        assert_eq!(val["error"]["code"], "general_project_delegation_forbidden");
        assert!(
            val["error"]["message"]
                .as_str()
                .unwrap_or("")
                .contains("/api/bots/{botId}/document-drafts"),
            "{val}"
        );

        let (st, val) = call(
            Method::POST,
            "/bots/bot-writer/delegate-af".to_string(),
            "desktop_owner:local-human",
            json!({
                "projectId": mixed_proj.id,
                "task": "Repo-wide task without paths"
            })
            .to_string()
            .into_bytes(),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{val}");
        assert_eq!(val["error"]["code"], "scope_paths_required");

        let (st, val) = call(
            Method::POST,
            "/bots/bot-writer/delegate-af".to_string(),
            "desktop_owner:local-human",
            json!({
                "projectId": mixed_proj.id,
                "targetPaths": ["docs/plan.md"],
                "task": "Out of code scope"
            })
            .to_string()
            .into_bytes(),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{val}");
        assert_eq!(val["error"]["code"], "outside_code_scope");

        let (st, val) = call(
            Method::POST,
            "/bots/bot-writer/delegate-af".to_string(),
            "desktop_owner:local-human",
            json!({
                "projectId": mixed_proj.id,
                "targetPaths": ["src/lib.rs"],
                "task": "In-scope but af start cannot enforce path scope"
            })
            .to_string()
            .into_bytes(),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{val}");
        assert_eq!(val["error"]["code"], "mixed_scope_unenforceable");

        let (st_unlinked, unlinked_val) = call(
            Method::POST,
            "/bots/bot-writer/document-drafts".to_string(),
            "desktop_owner:local-human",
            json!({
                "projectId": general_proj.id,
                "conversationId": "conv-unlinked",
                "clientMessageId": "cm-unlinked",
                "composition": "doc-stage1",
                "operation": "review",
                "documentId": "note.md",
                "task": "Unlinked conversation must fail"
            })
            .to_string()
            .into_bytes(),
        )
        .await;
        assert_eq!(st_unlinked, StatusCode::FORBIDDEN, "{unlinked_val}");
        assert_eq!(
            unlinked_val["error"]["code"],
            "conversation_project_unlinked"
        );

        let (st_l0, l0_val) = call(
            Method::POST,
            "/bots/bot-l0/document-drafts".to_string(),
            "desktop_owner:local-human",
            json!({
                "projectId": general_proj.id,
                "conversationId": "conv-gen",
                "clientMessageId": "cm-l0",
                "composition": "doc-stage1",
                "operation": "write",
                "documentId": "note.md",
                "task": "L0 bot must require policy approval"
            })
            .to_string()
            .into_bytes(),
        )
        .await;
        assert_eq!(st_l0, StatusCode::CONFLICT, "{l0_val}");
        assert_eq!(l0_val["error"]["code"], "approval_required");

        let (st_denied_pol, denied_pol_val) = call(
            Method::POST,
            "/bots/bot-denied/document-drafts".to_string(),
            "desktop_owner:local-human",
            json!({
                "projectId": general_proj.id,
                "conversationId": "conv-gen",
                "clientMessageId": "cm-denied-pol",
                "composition": "doc-stage1",
                "operation": "write",
                "documentId": "note.md",
                "task": "Denied read_local guard"
            })
            .to_string()
            .into_bytes(),
        )
        .await;
        assert_eq!(st_denied_pol, StatusCode::FORBIDDEN, "{denied_pol_val}");
        assert_eq!(denied_pol_val["error"]["code"], "policy_denied");

        #[cfg(unix)]
        {
            let (st, val) = call(
                Method::POST,
                "/bots/bot-writer/document-drafts".to_string(),
                "desktop_owner:local-human",
                json!({
                    "projectId": mixed_proj.id,
                    "conversationId": "conv-mix",
                    "clientMessageId": "cm-sym",
                    "composition": "doc-stage1",
                    "operation": "review",
                    "documentId": "docs/link-to-src.rs",
                    "task": "Review symlink into src"
                })
                .to_string()
                .into_bytes(),
            )
            .await;
            assert_eq!(st, StatusCode::FORBIDDEN, "{val}");
            assert_eq!(val["error"]["code"], "target_in_code_scope");
        }

        let (st, val) = call(
            Method::POST,
            "/bots/bot-writer/document-drafts".to_string(),
            "desktop_owner:local-human",
            json!({
                "projectId": mixed_proj.id,
                "conversationId": "conv-mix",
                "clientMessageId": "cm-in-scope",
                "composition": "doc-stage1",
                "operation": "write",
                "documentId": "src/lib.rs",
                "task": "Should fail inside code scope"
            })
            .to_string()
            .into_bytes(),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{val}");
        assert_eq!(val["error"]["code"], "target_in_code_scope");

        let (st, empty_val) = call(
            Method::POST,
            "/bots/bot-writer/document-drafts".to_string(),
            "desktop_owner:local-human",
            json!({
                "projectId": general_proj.id,
                "conversationId": "conv-gen",
                "clientMessageId": "cm-empty",
                "composition": "doc-stage1",
                "operation": "review",
                "documentId": "empty.md",
                "task": "Review empty doc"
            })
            .to_string()
            .into_bytes(),
        )
        .await;
        assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{empty_val}");
        assert_eq!(empty_val["status"], "invalid");
        assert!(empty_val["approvalId"].is_null());

        let req_body = json!({
            "projectId": general_proj.id,
            "conversationId": "conv-gen",
            "clientMessageId": "cm-1",
            "composition": "doc-stage1",
            "operation": "write",
            "documentId": "note.md",
            "task": "Polish intro"
        })
        .to_string()
        .into_bytes();
        let (st1, d1) = call(
            Method::POST,
            "/bots/bot-writer/document-drafts".to_string(),
            "desktop_owner:local-human",
            req_body.clone(),
        )
        .await;
        assert_eq!(st1, StatusCode::ACCEPTED, "{d1}");
        assert_eq!(d1["status"], "waiting_approval");
        let bot_run_id = d1["botRunId"].as_str().unwrap().to_string();
        let deliverable_id = d1["deliverableId"].as_str().unwrap().to_string();
        let approval_id = d1["approvalId"].as_str().unwrap().to_string();

        let (st2, d2) = call(
            Method::POST,
            "/bots/bot-writer/document-drafts".to_string(),
            "desktop_owner:local-human",
            req_body,
        )
        .await;
        assert_eq!(st2, StatusCode::ACCEPTED, "{d2}");
        assert_eq!(d2["botRunId"], bot_run_id);
        assert_eq!(d2["deliverableId"], deliverable_id);
        assert_eq!(d2["approvalId"], approval_id);

        assert_eq!(
            fs::read_to_string(&source_doc).unwrap(),
            "Initial planning document content.\n"
        );

        let (st_non_owner, non_owner_val) = call(
            Method::POST,
            format!("/bots/bot-writer/approvals/{approval_id}/execute"),
            "mobile:standard:phone-1",
            json!({ "decision": "approve" }).to_string().into_bytes(),
        )
        .await;
        assert_eq!(st_non_owner, StatusCode::FORBIDDEN, "{non_owner_val}");
        assert_eq!(non_owner_val["error"]["code"], "owner_required");

        let (st_wrong_bot, wrong_bot_val) = call(
            Method::POST,
            format!("/bots/bot-other/approvals/{approval_id}/execute"),
            "desktop_owner:local-human",
            json!({ "decision": "approve" }).to_string().into_bytes(),
        )
        .await;
        assert_eq!(st_wrong_bot, StatusCode::NOT_FOUND, "{wrong_bot_val}");
        assert_eq!(wrong_bot_val["error"]["code"], "approval_not_found");

        let (st_non_owner_deny_exec, non_owner_deny_exec_val) = call(
            Method::POST,
            format!("/bots/bot-writer/approvals/{approval_id}/execute"),
            "mobile:standard:phone-1",
            json!({ "decision": "deny" }).to_string().into_bytes(),
        )
        .await;
        assert_eq!(
            st_non_owner_deny_exec,
            StatusCode::FORBIDDEN,
            "{non_owner_deny_exec_val}"
        );
        assert_eq!(non_owner_deny_exec_val["error"]["code"], "owner_required");

        let (st_non_owner_deny, non_owner_deny_val) = call(
            Method::POST,
            format!("/bots/bot-writer/approvals/{approval_id}/deny"),
            "mobile:standard:phone-1",
            json!({}).to_string().into_bytes(),
        )
        .await;
        assert_eq!(
            st_non_owner_deny,
            StatusCode::FORBIDDEN,
            "{non_owner_deny_val}"
        );
        assert_eq!(non_owner_deny_val["error"]["code"], "owner_required");

        let d1_meta = db
            .lookup_document_draft_by_approval("bot-writer", &approval_id)
            .unwrap()
            .unwrap();
        assert!(!d1_meta.draft_rel_path.contains('/'));
        assert!(!d1_meta.draft_rel_path.contains('\\'));
        let d1_text =
            fs::read_to_string(data_dir.join("doc-drafts").join(&d1_meta.draft_rel_path)).unwrap();
        assert!(d1_text.contains("# Document Draft (write)"));

        let (st_seal, sealed) = call(
            Method::POST,
            format!("/bots/bot-writer/approvals/{approval_id}/execute"),
            "desktop_owner:local-human",
            json!({ "decision": "approve" }).to_string().into_bytes(),
        )
        .await;
        assert_eq!(st_seal, StatusCode::OK, "{sealed}");
        assert_eq!(sealed["receiptState"], "SEALED");
        assert_eq!(sealed["status"], "sealed");
        let sealed_file = data_dir.join("doc-drafts").join(&d1_meta.draft_rel_path);
        assert!(sealed_file.exists());

        let (art_sha, val_sha, signoff_id, effect_ref, stored_sealed): (
            String,
            String,
            Option<String>,
            Option<String>,
            String,
        ) = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT artifact_sha256, validators_sha256, signoff_approval_id, external_effect_ref, sealed_sha256 \
                     FROM bot_deliverables WHERE deliverable_id = ?1",
                    [&deliverable_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )?)
            })
            .unwrap();
        let expected_seal_input = json!([
            art_sha,
            val_sha,
            signoff_id.unwrap_or_default(),
            effect_ref.unwrap_or_default(),
        ])
        .to_string();
        let expected_seal_sha = sha256_lower_hex(expected_seal_input.as_bytes());
        assert_eq!(stored_sealed, expected_seal_sha);
        assert_eq!(sealed["sealedSha256"], expected_seal_sha);

        let (st_replay, _) = call(
            Method::POST,
            format!("/bots/bot-writer/approvals/{approval_id}/execute"),
            "desktop_owner:local-human",
            json!({ "decision": "approve" }).to_string().into_bytes(),
        )
        .await;
        assert_eq!(st_replay, StatusCode::CONFLICT);
        assert!(
            sealed_file.exists(),
            "SEALED artifact must survive duplicate /execute"
        );

        let sealed_events: i64 = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT COUNT(*) FROM bot_run_events WHERE run_id = ?1 AND type = 'deliverable.sealed'",
                    [&bot_run_id],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(sealed_events, 1);

        let (st_drift, drift_create) = call(
            Method::POST,
            "/bots/bot-writer/document-drafts".to_string(),
            "desktop_owner:local-human",
            json!({
                "projectId": general_proj.id,
                "conversationId": "conv-gen",
                "clientMessageId": "cm-drift",
                "composition": "doc-stage1",
                "operation": "review",
                "documentId": "note.md",
                "task": "Review before drift"
            })
            .to_string()
            .into_bytes(),
        )
        .await;
        assert_eq!(st_drift, StatusCode::ACCEPTED);
        let drift_aid = drift_create["approvalId"].as_str().unwrap().to_string();
        fs::write(&source_doc, "Modified after validation.\n").unwrap();
        let (st_drift_exec, drift_exec_val) = call(
            Method::POST,
            format!("/bots/bot-writer/approvals/{drift_aid}/execute"),
            "desktop_owner:local-human",
            json!({ "decision": "approve" }).to_string().into_bytes(),
        )
        .await;
        assert_eq!(st_drift_exec, StatusCode::CONFLICT, "{drift_exec_val}");
        assert_eq!(drift_exec_val["error"]["code"], "source_version_drift");

        let (st_tamper, tamper_create) = call(
            Method::POST,
            "/bots/bot-writer/document-drafts".to_string(),
            "desktop_owner:local-human",
            json!({
                "projectId": general_proj.id,
                "conversationId": "conv-gen",
                "clientMessageId": "cm-tamper",
                "composition": "doc-stage1",
                "operation": "review",
                "documentId": "note.md",
                "task": "Review before draft tamper"
            })
            .to_string()
            .into_bytes(),
        )
        .await;
        assert_eq!(st_tamper, StatusCode::ACCEPTED);
        let tamper_aid = tamper_create["approvalId"].as_str().unwrap().to_string();
        let tamper_meta = db
            .lookup_document_draft_by_approval("bot-writer", &tamper_aid)
            .unwrap()
            .unwrap();
        fs::write(
            data_dir
                .join("doc-drafts")
                .join(&tamper_meta.draft_rel_path),
            "tampered draft content",
        )
        .unwrap();
        let (st_tamper_exec, tamper_exec_val) = call(
            Method::POST,
            format!("/bots/bot-writer/approvals/{tamper_aid}/execute"),
            "desktop_owner:local-human",
            json!({ "decision": "approve" }).to_string().into_bytes(),
        )
        .await;
        assert_eq!(st_tamper_exec, StatusCode::CONFLICT, "{tamper_exec_val}");
        assert_eq!(tamper_exec_val["error"]["code"], "draft_hash_mismatch");

        let drafts_before_secret: usize =
            fs::read_dir(data_dir.join("doc-drafts")).unwrap().count();
        let fake_secret = format!("{}live_1234567890abcdefghijklmnop", "sk-");
        let (st_sec, sec_val) = call(
            Method::POST,
            "/bots/bot-writer/document-drafts".to_string(),
            "desktop_owner:local-human",
            json!({
                "projectId": general_proj.id,
                "conversationId": "conv-gen",
                "clientMessageId": "cm-secret-task",
                "composition": "doc-stage1",
                "operation": "write",
                "documentId": "note.md",
                "task": format!("Use token {fake_secret}")
            })
            .to_string()
            .into_bytes(),
        )
        .await;
        assert_eq!(st_sec, StatusCode::UNPROCESSABLE_ENTITY, "{sec_val}");
        assert_eq!(sec_val["status"], "invalid");
        let drafts_after_secret: usize = fs::read_dir(data_dir.join("doc-drafts")).unwrap().count();
        assert_eq!(drafts_before_secret, drafts_after_secret);
        let stored_sec_validators: String = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT validators_json FROM bot_deliverables WHERE deliverable_id = ?1",
                    [sec_val["deliverableId"].as_str().unwrap()],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert!(!stored_sec_validators.contains(&fake_secret));

        let deny_req_body = json!({
            "projectId": general_proj.id,
            "conversationId": "conv-gen",
            "clientMessageId": "cm-deny-replay",
            "composition": "doc-stage1",
            "operation": "review",
            "documentId": "note.md",
            "task": "Review to deny"
        })
        .to_string()
        .into_bytes();
        let (st_dr, dr_create) = call(
            Method::POST,
            "/bots/bot-writer/document-drafts".to_string(),
            "desktop_owner:local-human",
            deny_req_body.clone(),
        )
        .await;
        assert_eq!(st_dr, StatusCode::ACCEPTED, "{dr_create}");
        let dr_aid = dr_create["approvalId"].as_str().unwrap().to_string();
        let dr_meta = db
            .lookup_document_draft_by_approval("bot-writer", &dr_aid)
            .unwrap()
            .unwrap();
        let dr_file = data_dir.join("doc-drafts").join(&dr_meta.draft_rel_path);
        assert!(dr_file.exists());
        let (st_dr_deny, dr_deny_val) = call(
            Method::POST,
            format!("/bots/bot-writer/approvals/{dr_aid}/deny"),
            "desktop_owner:local-human",
            json!({}).to_string().into_bytes(),
        )
        .await;
        assert_eq!(st_dr_deny, StatusCode::OK, "{dr_deny_val}");
        assert!(!dr_file.exists());
        let (st_dr_replay, dr_replay_val) = call(
            Method::POST,
            "/bots/bot-writer/document-drafts".to_string(),
            "desktop_owner:local-human",
            deny_req_body,
        )
        .await;
        assert_eq!(st_dr_replay, StatusCode::ACCEPTED, "{dr_replay_val}");
        assert_eq!(dr_replay_val["status"], "rejected");

        let (st_ex2, ex2_create) = call(
            Method::POST,
            "/bots/bot-writer/document-drafts".to_string(),
            "desktop_owner:local-human",
            json!({
                "projectId": general_proj.id,
                "conversationId": "conv-gen",
                "clientMessageId": "cm-expire-exec",
                "composition": "doc-stage1",
                "operation": "review",
                "documentId": "note.md",
                "task": "Review to expire on execute"
            })
            .to_string()
            .into_bytes(),
        )
        .await;
        assert_eq!(st_ex2, StatusCode::ACCEPTED, "{ex2_create}");
        let ex2_aid = ex2_create["approvalId"].as_str().unwrap().to_string();
        let ex2_run = ex2_create["botRunId"].as_str().unwrap().to_string();
        let ex2_deliv = ex2_create["deliverableId"].as_str().unwrap().to_string();
        let ex2_meta = db
            .lookup_document_draft_by_approval("bot-writer", &ex2_aid)
            .unwrap()
            .unwrap();
        let ex2_file = data_dir.join("doc-drafts").join(&ex2_meta.draft_rel_path);
        assert!(ex2_file.exists());
        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE bot_approvals SET created_at = 1, expires_at = 2 WHERE approval_id = ?1",
                [&ex2_aid],
            )?;
            Ok(())
        })
        .unwrap();
        let (st_ex2_exec, ex2_exec_val) = call(
            Method::POST,
            format!("/bots/bot-writer/approvals/{ex2_aid}/execute"),
            "desktop_owner:local-human",
            json!({ "decision": "approve" }).to_string().into_bytes(),
        )
        .await;
        assert_eq!(st_ex2_exec, StatusCode::CONFLICT, "{ex2_exec_val}");
        assert_eq!(ex2_exec_val["error"]["code"], "approval_expired");
        assert!(!ex2_file.exists());
        let (ex2_appr_status, ex2_deliv_state, ex2_run_state): (String, String, String) = db
            .with_conn(|conn| {
                let a: String = conn.query_row(
                    "SELECT status FROM bot_approvals WHERE approval_id = ?1",
                    [&ex2_aid],
                    |r| r.get(0),
                )?;
                let d: String = conn.query_row(
                    "SELECT receipt_state FROM bot_deliverables WHERE deliverable_id = ?1",
                    [&ex2_deliv],
                    |r| r.get(0),
                )?;
                let r: String = conn.query_row(
                    "SELECT state FROM bot_runs WHERE run_id = ?1",
                    [&ex2_run],
                    |r| r.get(0),
                )?;
                Ok((a, d, r))
            })
            .unwrap();
        assert_eq!(ex2_appr_status, "expired");
        assert_eq!(ex2_deliv_state, "INVALID");
        assert_eq!(ex2_run_state, "CANCELLED");

        let (st_miss, miss_create) = call(
            Method::POST,
            "/bots/bot-writer/document-drafts".to_string(),
            "desktop_owner:local-human",
            json!({
                "projectId": general_proj.id,
                "conversationId": "conv-gen",
                "clientMessageId": "cm-missing-deliv",
                "composition": "doc-stage1",
                "operation": "review",
                "documentId": "note.md",
                "task": "Missing deliverable fail-closed test"
            })
            .to_string()
            .into_bytes(),
        )
        .await;
        assert_eq!(st_miss, StatusCode::ACCEPTED, "{miss_create}");
        let miss_aid = miss_create["approvalId"].as_str().unwrap().to_string();
        let miss_deliv = miss_create["deliverableId"].as_str().unwrap().to_string();
        db.with_write_tx(|tx| {
            tx.execute(
                "DELETE FROM bot_deliverables WHERE deliverable_id = ?1",
                [&miss_deliv],
            )?;
            Ok(())
        })
        .unwrap();
        let (st_miss_exec, miss_exec_val) = call(
            Method::POST,
            format!("/bots/bot-writer/approvals/{miss_aid}/execute"),
            "desktop_owner:local-human",
            json!({ "decision": "approve" }).to_string().into_bytes(),
        )
        .await;
        assert_eq!(st_miss_exec, StatusCode::CONFLICT, "{miss_exec_val}");
        assert_eq!(
            miss_exec_val["error"]["code"],
            "document_draft_deliverable_missing"
        );
        let (st_miss_appr, miss_appr_val) = call(
            Method::POST,
            format!("/bots/bot-writer/approvals/{miss_aid}/approve"),
            "desktop_owner:local-human",
            json!({}).to_string().into_bytes(),
        )
        .await;
        assert_eq!(st_miss_appr, StatusCode::CONFLICT, "{miss_appr_val}");
        assert_eq!(
            miss_appr_val["error"]["code"],
            "document_draft_deliverable_missing"
        );
        let (st_miss_non, miss_non_val) = call(
            Method::POST,
            format!("/bots/bot-writer/approvals/{miss_aid}/execute"),
            "mobile:standard:phone-1",
            json!({ "decision": "approve" }).to_string().into_bytes(),
        )
        .await;
        assert_eq!(st_miss_non, StatusCode::FORBIDDEN, "{miss_non_val}");
        assert_eq!(miss_non_val["error"]["code"], "owner_required");
        let miss_direct =
            db.consume_bot_approval_cas_unsigned(af_desk_db::write_bots::ConsumeBotApprovalInput {
                bot_id: "bot-writer",
                approval_id: &format!("  {miss_aid}  "),
                decision: "approve",
                run_id: None,
                step_id: None,
                expected_payload_sha256: None,
                expected_policy_epoch: None,
                channel: None,
                actor: "mobile:standard:phone-1",
            });
        assert!(matches!(
            miss_direct,
            Err(af_desk_db::DbError::Forbidden {
                code: "owner_required",
                ..
            })
        ));
        let miss_direct_deny =
            db.consume_bot_approval_cas_unsigned(af_desk_db::write_bots::ConsumeBotApprovalInput {
                bot_id: "bot-writer",
                approval_id: &format!("  {miss_aid}  "),
                decision: "deny",
                run_id: None,
                step_id: None,
                expected_payload_sha256: None,
                expected_policy_epoch: None,
                channel: None,
                actor: "mobile:standard:phone-1",
            });
        assert!(matches!(
            miss_direct_deny,
            Err(af_desk_db::DbError::Forbidden {
                code: "owner_required",
                ..
            })
        ));
        let miss_owner_cas =
            db.consume_bot_approval_cas(af_desk_db::write_bots::ConsumeBotApprovalInput {
                bot_id: "bot-writer",
                approval_id: &format!("  {miss_aid}  "),
                decision: "approve",
                run_id: None,
                step_id: None,
                expected_payload_sha256: None,
                expected_policy_epoch: None,
                channel: None,
                actor: "desktop_owner:local-human",
            });
        assert!(matches!(
            miss_owner_cas,
            Err(af_desk_db::DbError::Conflict {
                code: "document_draft_requires_execute",
                ..
            })
        ));
        let (st_miss_deny, miss_deny_val) = call(
            Method::POST,
            format!("/bots/bot-writer/approvals/{miss_aid}/execute"),
            "desktop_owner:local-human",
            json!({ "decision": "deny" }).to_string().into_bytes(),
        )
        .await;
        assert_eq!(st_miss_deny, StatusCode::OK, "{miss_deny_val}");
        assert_eq!(miss_deny_val["status"], "denied");

        let (st_mm, mm_create) = call(
            Method::POST,
            "/bots/bot-writer/document-drafts".to_string(),
            "desktop_owner:local-human",
            json!({
                "projectId": general_proj.id,
                "conversationId": "conv-gen",
                "clientMessageId": "cm-mismatch-deliv",
                "composition": "doc-stage1",
                "operation": "review",
                "documentId": "note.md",
                "task": "Mismatched deliverable test"
            })
            .to_string()
            .into_bytes(),
        )
        .await;
        assert_eq!(st_mm, StatusCode::ACCEPTED, "{mm_create}");
        let mm_aid = mm_create["approvalId"].as_str().unwrap().to_string();
        let mm_deliv = mm_create["deliverableId"].as_str().unwrap().to_string();
        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE bot_deliverables SET bot_id = 'bot-other' WHERE deliverable_id = ?1",
                [&mm_deliv],
            )?;
            Ok(())
        })
        .unwrap();
        let (st_mm_exec, mm_exec_val) = call(
            Method::POST,
            format!("/bots/bot-writer/approvals/{mm_aid}/execute"),
            "desktop_owner:local-human",
            json!({ "decision": "approve" }).to_string().into_bytes(),
        )
        .await;
        assert_eq!(st_mm_exec, StatusCode::NOT_FOUND, "{mm_exec_val}");
        assert_eq!(mm_exec_val["error"]["code"], "approval_not_found");

        let (st_ep, ep_create) = call(
            Method::POST,
            "/bots/bot-writer/document-drafts".to_string(),
            "desktop_owner:local-human",
            json!({
                "projectId": general_proj.id,
                "conversationId": "conv-gen",
                "clientMessageId": "cm-epoch-exec",
                "composition": "doc-stage1",
                "operation": "review",
                "documentId": "note.md",
                "task": "Epoch mismatch on execute test"
            })
            .to_string()
            .into_bytes(),
        )
        .await;
        assert_eq!(st_ep, StatusCode::ACCEPTED, "{ep_create}");
        let ep_aid = ep_create["approvalId"].as_str().unwrap().to_string();
        let ep_meta = db
            .lookup_document_draft_by_approval("bot-writer", &ep_aid)
            .unwrap()
            .unwrap();
        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE bots SET policy_epoch = policy_epoch + 1 WHERE bot_id = 'bot-writer'",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        let seal_epoch_err =
            db.seal_document_draft_approval(&af_desk_db::write_bots::SealDocumentDraftInput {
                bot_id: "bot-writer",
                approval_id: &ep_aid,
                run_id: None,
                step_id: None,
                expected_payload_sha256: None,
                expected_policy_epoch: None,
                channel: None,
                actor: "desktop_owner:local-human",
                caller_is_owner: true,
                expected_project_path: &general_proj.path,
                verified_source_sha256: &ep_meta.source_sha256,
                verified_draft_sha256: &ep_meta.draft_sha256,
            });
        assert!(matches!(
            seal_epoch_err,
            Err(af_desk_db::DbError::Conflict {
                code: "approval_epoch_mismatch",
                ..
            })
        ));
        let (ep_appr_status, ep_deliv_state, ep_run_state): (String, String, String) = db
            .with_conn(|conn| {
                let a: String = conn.query_row(
                    "SELECT status FROM bot_approvals WHERE approval_id = ?1",
                    [&ep_aid],
                    |r| r.get(0),
                )?;
                let d: String = conn.query_row(
                    "SELECT receipt_state FROM bot_deliverables WHERE deliverable_id = ?1",
                    [&ep_meta.deliverable_id],
                    |r| r.get(0),
                )?;
                let r: String = conn.query_row(
                    "SELECT state FROM bot_runs WHERE run_id = ?1",
                    [&ep_meta.run_id],
                    |r| r.get(0),
                )?;
                Ok((a, d, r))
            })
            .unwrap();
        assert_eq!(ep_appr_status, "void");
        assert_eq!(ep_deliv_state, "INVALID");
        assert_eq!(ep_run_state, "CANCELLED");
        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE bots SET policy_epoch = policy_epoch - 1 WHERE bot_id = 'bot-writer'",
                [],
            )?;
            Ok(())
        })
        .unwrap();

        let (st_r3, r3_create) = call(
            Method::POST,
            "/bots/bot-writer/document-drafts".to_string(),
            "desktop_owner:local-human",
            json!({
                "projectId": general_proj.id,
                "conversationId": "conv-gen",
                "clientMessageId": "cm-r3-guards",
                "composition": "doc-stage1",
                "operation": "review",
                "documentId": "note.md",
                "task": "R3 guard checks"
            })
            .to_string()
            .into_bytes(),
        )
        .await;
        assert_eq!(st_r3, StatusCode::ACCEPTED, "{r3_create}");
        let r3_aid = r3_create["approvalId"].as_str().unwrap().to_string();
        let r3_run = r3_create["botRunId"].as_str().unwrap().to_string();
        let r3_deliv = r3_create["deliverableId"].as_str().unwrap().to_string();
        let r3_meta = db
            .lookup_document_draft_by_approval("bot-writer", &r3_aid)
            .unwrap()
            .unwrap();
        let r3_file = data_dir.join("doc-drafts").join(&r3_meta.draft_rel_path);
        assert!(r3_file.exists());

        let (st_pad_deny_non, pad_deny_non_val) = call(
            Method::POST,
            format!("/bots/bot-writer/approvals/ {r3_aid} /deny"),
            "mobile:standard:phone-1",
            json!({}).to_string().into_bytes(),
        )
        .await;
        assert_eq!(st_pad_deny_non, StatusCode::FORBIDDEN, "{pad_deny_non_val}");
        assert_eq!(pad_deny_non_val["error"]["code"], "owner_required");

        let (st_appr_owner, appr_owner_val) = call(
            Method::POST,
            format!("/bots/bot-writer/approvals/ {r3_aid} /approve"),
            "desktop_owner:local-human",
            json!({}).to_string().into_bytes(),
        )
        .await;
        assert_eq!(st_appr_owner, StatusCode::CONFLICT, "{appr_owner_val}");
        assert_eq!(
            appr_owner_val["error"]["code"],
            "document_draft_requires_execute"
        );

        let r3_padded = format!("  {r3_aid}  ");
        assert!(matches!(
            db.approve_bot_approval_only_unsigned(
                "bot-writer",
                &r3_padded,
                "mobile:standard:phone-1"
            ),
            Err(af_desk_db::DbError::Forbidden {
                code: "owner_required",
                ..
            })
        ));
        assert!(matches!(
            db.approve_bot_approval_only("bot-writer", &r3_padded, "desktop_owner:local-human"),
            Err(af_desk_db::DbError::Conflict {
                code: "document_draft_requires_execute",
                ..
            })
        ));

        let (st_pad_deny_ok, pad_deny_ok_val) = call(
            Method::POST,
            format!("/bots/bot-writer/approvals/ {r3_aid} /deny"),
            "desktop_owner:local-human",
            json!({}).to_string().into_bytes(),
        )
        .await;
        assert_eq!(st_pad_deny_ok, StatusCode::OK, "{pad_deny_ok_val}");
        assert!(!r3_file.exists());
        let (r3_receipt_state, r3_run_state): (String, String) = db
            .with_conn(|conn| {
                let rs: String = conn.query_row(
                    "SELECT receipt_state FROM bot_deliverables WHERE deliverable_id = ?1",
                    [&r3_deliv],
                    |r| r.get(0),
                )?;
                let run_s: String = conn.query_row(
                    "SELECT state FROM bot_runs WHERE run_id = ?1",
                    [&r3_run],
                    |r| r.get(0),
                )?;
                Ok((rs, run_s))
            })
            .unwrap();
        assert_eq!(r3_receipt_state, "INVALID");
        assert_eq!(r3_run_state, "CANCELLED");

        let (st_void_src, void_src) = call(
            Method::POST,
            "/bots/bot-writer/document-drafts".to_string(),
            "desktop_owner:local-human",
            json!({
                "projectId": general_proj.id,
                "conversationId": "conv-gen",
                "clientMessageId": "cm-void-via-bot-update",
                "composition": "doc-stage1",
                "operation": "review",
                "documentId": "note.md",
                "task": "Void via bot update"
            })
            .to_string()
            .into_bytes(),
        )
        .await;
        assert_eq!(st_void_src, StatusCode::ACCEPTED, "{void_src}");
        let vu_aid = void_src["approvalId"].as_str().unwrap().to_string();
        let vu_run = void_src["botRunId"].as_str().unwrap().to_string();
        let vu_deliv = void_src["deliverableId"].as_str().unwrap().to_string();
        let vu_meta = db
            .lookup_document_draft_by_approval("bot-writer", &vu_aid)
            .unwrap()
            .unwrap();
        let vu_file = data_dir.join("doc-drafts").join(&vu_meta.draft_rel_path);
        assert!(vu_file.exists());
        db.update_bot("bot-writer", &json!({ "displayName": "Writer Renamed" }))
            .unwrap();
        let (vu_appr_status, vu_deliv_state, vu_run_state): (String, String, String) = db
            .with_conn(|conn| {
                let a: String = conn.query_row(
                    "SELECT status FROM bot_approvals WHERE approval_id = ?1",
                    [&vu_aid],
                    |r| r.get(0),
                )?;
                let d: String = conn.query_row(
                    "SELECT receipt_state FROM bot_deliverables WHERE deliverable_id = ?1",
                    [&vu_deliv],
                    |r| r.get(0),
                )?;
                let r: String = conn.query_row(
                    "SELECT state FROM bot_runs WHERE run_id = ?1",
                    [&vu_run],
                    |r| r.get(0),
                )?;
                Ok((a, d, r))
            })
            .unwrap();
        assert_eq!(vu_appr_status, "void");
        assert_eq!(vu_deliv_state, "INVALID");
        assert_eq!(vu_run_state, "CANCELLED");

        let mut stale_files = Vec::new();
        for idx in 0..5 {
            let (st_s, s_val) = call(
                Method::POST,
                "/bots/bot-writer/document-drafts".to_string(),
                "desktop_owner:local-human",
                json!({
                    "projectId": general_proj.id,
                    "conversationId": "conv-gen",
                    "clientMessageId": format!("cm-sweep-page-{idx}"),
                    "composition": "doc-stage1",
                    "operation": "review",
                    "documentId": "note.md",
                    "task": format!("Sweep pagination item {idx}")
                })
                .to_string()
                .into_bytes(),
            )
            .await;
            assert_eq!(st_s, StatusCode::ACCEPTED, "{s_val}");
            let s_aid = s_val["approvalId"].as_str().unwrap().to_string();
            let s_meta = db
                .lookup_document_draft_by_approval("bot-writer", &s_aid)
                .unwrap()
                .unwrap();
            let s_file = data_dir.join("doc-drafts").join(&s_meta.draft_rel_path);
            assert!(s_file.exists());
            db.with_write_tx(|tx| {
                tx.execute(
                    "UPDATE bot_approvals SET status = 'void' WHERE approval_id = ?1",
                    [&s_aid],
                )?;
                Ok(())
            })
            .unwrap();
            stale_files.push(s_file);
        }
        let (st_keep, keep_val) = call(
            Method::POST,
            "/bots/bot-writer/document-drafts".to_string(),
            "desktop_owner:local-human",
            json!({
                "projectId": general_proj.id,
                "conversationId": "conv-gen",
                "clientMessageId": "cm-sweep-keep-active",
                "composition": "doc-stage1",
                "operation": "review",
                "documentId": "note.md",
                "task": "Active draft must survive sweep"
            })
            .to_string()
            .into_bytes(),
        )
        .await;
        assert_eq!(st_keep, StatusCode::ACCEPTED, "{keep_val}");
        let keep_aid = keep_val["approvalId"].as_str().unwrap().to_string();
        let keep_meta = db
            .lookup_document_draft_by_approval("bot-writer", &keep_aid)
            .unwrap()
            .unwrap();
        let keep_file = data_dir.join("doc-drafts").join(&keep_meta.draft_rel_path);
        assert!(keep_file.exists());

        let first_page = db.list_stale_doc_draft_rel_paths_page(None, 2).unwrap();
        assert!(first_page.next_cursor.is_some());
        let second_page = db
            .list_stale_doc_draft_rel_paths_page(first_page.next_cursor.as_deref(), 2)
            .unwrap();
        assert!(second_page.next_cursor.is_some());

        let swept_count = sweep_stale_doc_draft_artifacts_with_page_size(&db, &data_dir, 2).await;
        assert!(swept_count >= 5, "swept_count={swept_count}");
        assert!(!vu_file.exists());
        for f in &stale_files {
            assert!(!f.exists(), "stale file was not swept: {}", f.display());
        }
        assert!(keep_file.exists(), "active draft file must not be swept");
        assert!(
            sealed_file.exists(),
            "SEALED artifact file must not be swept"
        );

        let hr_approval_id = format!("hr-appr-{}", new_uuid());
        let hr_run_id = format!("hr-run-{}", new_uuid());
        let now = af_desk_db::write::now_millis();
        db.with_write_tx(|tx| {
            tx.execute(
                "INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, routine_id, root_principal, taint, \
                 authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at) \
                 VALUES (?1, 'bot-writer', 'custom', 'hr-chain', NULL, 'owner', 0, 1, 1, 'WAITING_APPROVAL', 1, ?2, ?2)",
                af_desk_db::rusqlite::params![hr_run_id, now],
            )?;
            let bot_epoch: i64 = tx.query_row(
                "SELECT policy_epoch FROM bots WHERE bot_id = 'bot-writer'",
                [],
                |r| r.get(0),
            )?;
            tx.execute(
                "INSERT INTO bot_approvals (approval_id, bot_id, run_id, action_id, action_class, reversible, tainted, \
                 payload_sha256, policy_epoch, status, created_at, expires_at) \
                 VALUES (?1, 'bot-writer', ?2, 'hr-act', 'destructive', 0, 0, ?3, ?4, 'pending', ?5, ?6)",
                af_desk_db::rusqlite::params![
                    hr_approval_id,
                    hr_run_id,
                    "a".repeat(64),
                    bot_epoch,
                    now,
                    now + 600_000,
                ],
            )?;
            Ok(())
        })
        .unwrap();
        let hr_padded = format!("  {hr_approval_id}  ");
        let hr_consume_err =
            db.consume_bot_approval_cas_unsigned(af_desk_db::write_bots::ConsumeBotApprovalInput {
                bot_id: "bot-writer",
                approval_id: &hr_padded,
                decision: "approve",
                run_id: Some(&hr_run_id),
                step_id: Some("hr-act"),
                expected_payload_sha256: None,
                expected_policy_epoch: None,
                channel: None,
                actor: "mobile:standard:phone-1",
            });
        assert!(
            matches!(
                hr_consume_err,
                Err(af_desk_db::DbError::Forbidden {
                    code: "biometric_required",
                    ..
                })
            ),
            "expected biometric_required, got {hr_consume_err:?}"
        );
        let hr_approve_err = db.approve_bot_approval_only_unsigned(
            "bot-writer",
            &hr_padded,
            "mobile:standard:phone-1",
        );
        assert!(
            matches!(
                hr_approve_err,
                Err(af_desk_db::DbError::Forbidden {
                    code: "biometric_required",
                    ..
                })
            ),
            "expected biometric_required, got {hr_approve_err:?}"
        );
        let hr_status: String = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT status FROM bot_approvals WHERE approval_id = ?1",
                    [&hr_approval_id],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(hr_status, "pending");

        let (st_estop_draft, estop_draft) = call(
            Method::POST,
            "/bots/bot-writer/document-drafts".to_string(),
            "desktop_owner:local-human",
            json!({
                "projectId": general_proj.id,
                "conversationId": "conv-gen",
                "clientMessageId": "cm-estop-void",
                "composition": "doc-stage1",
                "operation": "review",
                "documentId": "note.md",
                "task": "Draft voided by estop"
            })
            .to_string()
            .into_bytes(),
        )
        .await;
        assert_eq!(st_estop_draft, StatusCode::ACCEPTED, "{estop_draft}");
        let es_aid = estop_draft["approvalId"].as_str().unwrap().to_string();
        let es_run = estop_draft["botRunId"].as_str().unwrap().to_string();
        let es_deliv = estop_draft["deliverableId"].as_str().unwrap().to_string();
        db.set_estop(true).unwrap();
        let (es_appr, es_deliv_state, es_run_state): (String, String, String) = db
            .with_conn(|conn| {
                let a: String = conn.query_row(
                    "SELECT status FROM bot_approvals WHERE approval_id = ?1",
                    [&es_aid],
                    |r| r.get(0),
                )?;
                let d: String = conn.query_row(
                    "SELECT receipt_state FROM bot_deliverables WHERE deliverable_id = ?1",
                    [&es_deliv],
                    |r| r.get(0),
                )?;
                let r: String = conn.query_row(
                    "SELECT state FROM bot_runs WHERE run_id = ?1",
                    [&es_run],
                    |r| r.get(0),
                )?;
                Ok((a, d, r))
            })
            .unwrap();
        assert_eq!(es_appr, "void");
        assert_eq!(es_deliv_state, "INVALID");
        assert_eq!(es_run_state, "ESTOPPED");

        db.set_estop(false).unwrap();

        let (st_unval, unval_create) = call(
            Method::POST,
            "/bots/bot-writer/document-drafts".to_string(),
            "desktop_owner:local-human",
            json!({
                "projectId": general_proj.id,
                "conversationId": "conv-gen",
                "clientMessageId": "cm-not-validated",
                "composition": "doc-stage1",
                "operation": "review",
                "documentId": "note.md",
                "task": "Not validated state test"
            })
            .to_string()
            .into_bytes(),
        )
        .await;
        assert_eq!(st_unval, StatusCode::ACCEPTED, "{unval_create}");
        let unval_aid = unval_create["approvalId"].as_str().unwrap().to_string();
        let unval_deliv = unval_create["deliverableId"].as_str().unwrap().to_string();
        let unval_meta = db
            .lookup_document_draft_by_approval("bot-writer", &unval_aid)
            .unwrap()
            .unwrap();
        let unval_file = data_dir.join("doc-drafts").join(&unval_meta.draft_rel_path);
        assert!(unval_file.exists());
        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE bot_deliverables SET receipt_state = 'INVALID' WHERE deliverable_id = ?1",
                [&unval_deliv],
            )?;
            Ok(())
        })
        .unwrap();
        let (st_unval_exec, unval_exec_val) = call(
            Method::POST,
            format!("/bots/bot-writer/approvals/{unval_aid}/execute"),
            "desktop_owner:local-human",
            json!({ "decision": "approve" }).to_string().into_bytes(),
        )
        .await;
        assert_eq!(st_unval_exec, StatusCode::CONFLICT, "{unval_exec_val}");
        assert_eq!(unval_exec_val["error"]["code"], "deliverable_not_validated");
        assert!(!unval_file.exists());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let unreadable = general_dir.join("locked.md");
            fs::write(&unreadable, "Secret locked content.\n").unwrap();
            let mut perms = fs::metadata(&unreadable).unwrap().permissions();
            perms.set_mode(0o000);
            fs::set_permissions(&unreadable, perms).unwrap();
            let (st_unreadable, unreadable_val) = call(
                Method::POST,
                "/bots/bot-writer/document-drafts".to_string(),
                "desktop_owner:local-human",
                json!({
                    "projectId": general_proj.id,
                    "conversationId": "conv-gen",
                    "clientMessageId": "cm-locked",
                    "composition": "doc-stage1",
                    "operation": "review",
                    "documentId": "locked.md",
                    "task": "Read unreadable file"
                })
                .to_string()
                .into_bytes(),
            )
            .await;
            let mut restore = fs::metadata(&unreadable).unwrap().permissions();
            restore.set_mode(0o600);
            let _ = fs::set_permissions(&unreadable, restore);
            assert_eq!(st_unreadable, StatusCode::BAD_REQUEST, "{unreadable_val}");
            assert_eq!(unreadable_val["error"]["code"], "document_unreadable");
        }

        let big_source = general_dir.join("large.md");
        fs::write(&big_source, "a".repeat(500 * 1024)).unwrap();
        let drafts_before_big = fs::read_dir(data_dir.join("doc-drafts")).unwrap().count();
        let (st_too_big, too_big_val) = call(
            Method::POST,
            "/bots/bot-writer/document-drafts".to_string(),
            "desktop_owner:local-human",
            json!({
                "projectId": general_proj.id,
                "conversationId": "conv-gen",
                "clientMessageId": "cm-draft-too-large",
                "composition": "doc-stage1",
                "operation": "review",
                "documentId": "large.md",
                "task": "t".repeat(300 * 1024)
            })
            .to_string()
            .into_bytes(),
        )
        .await;
        assert_eq!(st_too_big, StatusCode::BAD_REQUEST, "{too_big_val}");
        assert_eq!(too_big_val["error"]["code"], "draft_too_large");
        assert_eq!(
            fs::read_dir(data_dir.join("doc-drafts")).unwrap().count(),
            drafts_before_big
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn r2_security_guards_tickets_hardlinks_owner_order_toctou_and_sweeper() {
        let dir = std::env::temp_dir().join(format!(
            "af-doc-drafts-r2-{}",
            af_desk_db::write::new_uuid()
        ));
        let data_dir = dir.join("data");
        let general_dir = dir.join("general-notes");
        fs::create_dir_all(&data_dir).unwrap();
        fs::create_dir_all(&general_dir).unwrap();
        let source_doc = general_dir.join("note.md");
        fs::write(&source_doc, "R2 security test content.\n").unwrap();

        let db = Arc::new(
            af_desk_db::DeskDb::open(
                &data_dir.join("agentflow.db"),
                Some(&af_desk_db::test_support::migrations_dir()),
            )
            .unwrap(),
        );
        let (general_proj, _) = db
            .create_project(&json!({
                "id": "proj-r2",
                "name": "R2 Notes",
                "path": general_dir,
                "projectMode": "general"
            }))
            .unwrap();
        db.create_bot(&json!({
            "botId": "bot-r2",
            "displayName": "R2 Writer",
            "slug": "r2-writer",
            "domain": "custom",
            "state": "active",
            "autonomyLevel": 1
        }))
        .unwrap();
        db.with_write_tx(|tx| {
            tx.execute(
                "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, title, provider, autonomy, status, cwd, created_at, updated_at) \
                 VALUES ('conv-r2', 'proj-r2', 'agent', 'owner', 'general', 'kr2', '{}', 'R2', 'test-provider', 'supervised', 'idle', '/tmp', '2026-12-28T00:00:00Z', '2026-12-28T00:00:00Z')",
                [],
            )?;
            Ok(())
        })
        .unwrap();

        let model_discovery = ModelDiscoveryCache::new(None);
        let b2 = Arc::new(Batch2State::default());
        let b3 = Arc::new(Batch3State::default());
        let b4 = Arc::new(Batch4State::default());
        let host_state = HostRuntimeState::new(HostMode::Normal);
        let ingress = IngressMode::Local;
        let call = |method: Method, path: String, actor: &str, body_bytes: Vec<u8>| {
            let db = Arc::clone(&db);
            let b2 = Arc::clone(&b2);
            let b3 = Arc::clone(&b3);
            let b4 = Arc::clone(&b4);
            let data_dir = data_dir.clone();
            let model_discovery = &model_discovery;
            let host_state = &host_state;
            let ingress = &ingress;
            let actor = actor.to_string();
            Box::pin(async move {
                let ctx = Batch3Context {
                    model_discovery,
                    db: &db,
                    b2: &b2,
                    state: &b3,
                    realtime: &b4,
                    data_dir: &data_dir,
                    host_state,
                    ingress_mode: ingress,
                    actor: &actor,
                    install_token: "tok",
                    version: "0.1.0",
                    port: 0,
                    csp_host: None,
                    skip_csp: true,
                    bearer_token: None,
                    raw_query: None,
                    body: &body_bytes,
                };
                let resp = match crate::routes_batch3::bots_platform::handle(&method, &path, &ctx)
                    .await
                {
                    Some(r) => r,
                    None => crate::routes_batch3::bot_approvals::try_handle(&method, &path, &ctx)
                        .await
                        .expect("route matched"),
                };
                let status = resp.status();
                let bytes = resp.into_body().collect().await.unwrap().to_bytes();
                let val: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
                (status, val)
            })
        };

        let create_draft = |cmid: &str| {
            call(
                Method::POST,
                "/bots/bot-r2/document-drafts".to_string(),
                "desktop_owner:local-human",
                json!({
                    "projectId": general_proj.id,
                    "conversationId": "conv-r2",
                    "clientMessageId": cmid,
                    "composition": "doc-stage1",
                    "operation": "review",
                    "documentId": "note.md",
                    "task": cmid
                })
                .to_string()
                .into_bytes(),
            )
        };

        let (st, d1) = create_draft("r2-ticket").await;
        assert_eq!(st, StatusCode::ACCEPTED, "{d1}");
        let aid1 = d1["approvalId"].as_str().unwrap().to_string();
        let (sha1, ep1): (String, i64) = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT payload_sha256, policy_epoch FROM bot_approvals WHERE approval_id = ?1",
                    [&aid1],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?)
            })
            .unwrap();
        for action in ["approve", "deny"] {
            let issue_err = db
                .issue_bot_action_ticket(&af_desk_db::channel_tickets::IssueBotActionTicketInput {
                    approval_id: format!("  {aid1}  "),
                    action: action.to_string(),
                    payload_sha256: sha1.clone(),
                    policy_epoch: ep1,
                    channel: "desktop".to_string(),
                    device_binding: "mobile:standard:phone-1".to_string(),
                    nonce: format!("nonce-{action}"),
                    mac: "b".repeat(64),
                    ttl_ms: Some(60_000),
                })
                .expect_err("ticket issue must reject deliverable_signoff");
            assert!(matches!(
                issue_err,
                af_desk_db::DbError::Conflict {
                    code: "document_draft_requires_execute",
                    ..
                }
            ));
            let fake_tid = format!("btkt-signoff-{action}");
            let fake_mac = "c".repeat(64);
            let now = af_desk_db::write::now_millis();
            db.with_write_tx(|tx| {
                tx.execute(
                    "INSERT INTO action_tickets \
                     (ticket_id, card_id, approval_id, action, payload_sha256, bot_id, \
                      policy_epoch, channel, device_binding, exp, nonce, mac, status) \
                     VALUES (?1, ?2, ?3, ?4, ?5, 'bot-r2', ?6, 'desktop', 'mobile:standard:phone-1', ?7, ?8, ?9, 'pending')",
                    af_desk_db::rusqlite::params![
                        fake_tid,
                        format!("card:{aid1}"),
                        aid1,
                        action,
                        sha1,
                        ep1,
                        now + 60_000,
                        format!("n-{action}"),
                        fake_mac,
                    ],
                )?;
                Ok(())
            })
            .unwrap();
            let consume_err = db
                .consume_bot_action_ticket(&fake_tid, &fake_mac, "mobile:standard:phone-1", None)
                .expect_err("ticket consume must reject deliverable_signoff");
            assert!(matches!(
                consume_err,
                af_desk_db::DbError::Conflict {
                    code: "document_draft_requires_execute",
                    ..
                }
            ));
        }

        let (st_email, email_val) = call(
            Method::POST,
            format!("/bots/bot-r2/approvals/{aid1}/execute"),
            "desktop_owner:local-human",
            json!({ "decision": "approve", "channel": "email" })
                .to_string()
                .into_bytes(),
        )
        .await;
        assert_eq!(st_email, StatusCode::FORBIDDEN, "{email_val}");
        assert_eq!(
            email_val["error"]["code"],
            "email_approval_channel_forbidden"
        );

        let meta1 = db
            .lookup_document_draft_by_approval("bot-r2", &aid1)
            .unwrap()
            .unwrap();
        let non_owner_seal =
            db.seal_document_draft_approval(&af_desk_db::write_bots::SealDocumentDraftInput {
                bot_id: "bot-r2",
                approval_id: &aid1,
                run_id: None,
                step_id: None,
                expected_payload_sha256: None,
                expected_policy_epoch: None,
                channel: None,
                actor: "mobile:standard:phone-1",
                caller_is_owner: false,
                expected_project_path: &general_proj.path,
                verified_source_sha256: &meta1.source_sha256,
                verified_draft_sha256: &meta1.draft_sha256,
            });
        assert!(matches!(
            non_owner_seal,
            Err(af_desk_db::DbError::Forbidden {
                code: "owner_required",
                ..
            })
        ));

        let toctou_err = db.seal_document_draft_approval_with_verify(
            &af_desk_db::write_bots::SealDocumentDraftInput {
                bot_id: "bot-r2",
                approval_id: &aid1,
                run_id: None,
                step_id: None,
                expected_payload_sha256: None,
                expected_policy_epoch: None,
                channel: None,
                actor: "desktop_owner:local-human",
                caller_is_owner: true,
                expected_project_path: &general_proj.path,
                verified_source_sha256: &meta1.source_sha256,
                verified_draft_sha256: &meta1.draft_sha256,
            },
            || {
                Err(af_desk_db::DbError::Conflict {
                    code: "source_version_drift",
                    message: "Simulated mid-flight mutation".to_string(),
                })
            },
        );
        assert!(matches!(
            toctou_err,
            Err(af_desk_db::DbError::Conflict {
                code: "source_version_drift",
                ..
            })
        ));
        let (aid1_st, deliv1_st, run1_st): (String, String, String) = db
            .with_conn(|conn| {
                let a = conn.query_row(
                    "SELECT status FROM bot_approvals WHERE approval_id = ?1",
                    [&aid1],
                    |r| r.get(0),
                )?;
                let d = conn.query_row(
                    "SELECT receipt_state FROM bot_deliverables WHERE deliverable_id = ?1",
                    [&meta1.deliverable_id],
                    |r| r.get(0),
                )?;
                let r = conn.query_row(
                    "SELECT state FROM bot_runs WHERE run_id = ?1",
                    [&meta1.run_id],
                    |r| r.get(0),
                )?;
                Ok((a, d, r))
            })
            .unwrap();
        assert_eq!(aid1_st, "pending");
        assert_eq!(deliv1_st, "VALIDATED");
        assert_eq!(run1_st, "AWAITING_SIGNOFF");

        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE bot_runs SET state = 'CANCELLED' WHERE run_id = ?1",
                [&meta1.run_id],
            )?;
            Ok(())
        })
        .unwrap();
        let bad_run_seal =
            db.seal_document_draft_approval(&af_desk_db::write_bots::SealDocumentDraftInput {
                bot_id: "bot-r2",
                approval_id: &aid1,
                run_id: None,
                step_id: None,
                expected_payload_sha256: None,
                expected_policy_epoch: None,
                channel: None,
                actor: "desktop_owner:local-human",
                caller_is_owner: true,
                expected_project_path: &general_proj.path,
                verified_source_sha256: &meta1.source_sha256,
                verified_draft_sha256: &meta1.draft_sha256,
            });
        assert!(matches!(
            bad_run_seal,
            Err(af_desk_db::DbError::Conflict {
                code: "bot_run_state_conflict",
                ..
            })
        ));
        let run1_after: String = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT state FROM bot_runs WHERE run_id = ?1",
                    [&meta1.run_id],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(run1_after, "CANCELLED");

        let (st_cor, d_cor) = create_draft("r2-corrupted").await;
        assert_eq!(st_cor, StatusCode::ACCEPTED, "{d_cor}");
        let aid_cor = d_cor["approvalId"].as_str().unwrap().to_string();
        let deliv_cor = d_cor["deliverableId"].as_str().unwrap().to_string();
        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE bot_deliverables SET validators_json = '{broken' WHERE deliverable_id = ?1",
                [&deliv_cor],
            )?;
            Ok(())
        })
        .unwrap();
        let (st_non_cor_exec, non_cor_exec_val) = call(
            Method::POST,
            format!("/bots/bot-r2/approvals/{aid_cor}/execute"),
            "mobile:standard:phone-1",
            json!({ "decision": "approve" }).to_string().into_bytes(),
        )
        .await;
        assert_eq!(st_non_cor_exec, StatusCode::FORBIDDEN, "{non_cor_exec_val}");
        assert_eq!(non_cor_exec_val["error"]["code"], "owner_required");
        let (st_non_cor_appr, non_cor_appr_val) = call(
            Method::POST,
            format!("/bots/bot-r2/approvals/{aid_cor}/approve"),
            "mobile:standard:phone-1",
            json!({}).to_string().into_bytes(),
        )
        .await;
        assert_eq!(st_non_cor_appr, StatusCode::FORBIDDEN, "{non_cor_appr_val}");
        assert_eq!(non_cor_appr_val["error"]["code"], "owner_required");
        let (st_owner_cor_deny, owner_cor_deny_val) = call(
            Method::POST,
            format!("/bots/bot-r2/approvals/{aid_cor}/deny"),
            "desktop_owner:local-human",
            json!({}).to_string().into_bytes(),
        )
        .await;
        assert_eq!(st_owner_cor_deny, StatusCode::OK, "{owner_cor_deny_val}");
        assert_eq!(owner_cor_deny_val["status"], "denied");

        let (st_cap, d_cap) = create_draft("r2-cap-void").await;
        assert_eq!(st_cap, StatusCode::ACCEPTED, "{d_cap}");
        let deliv_cap = d_cap["deliverableId"].as_str().unwrap().to_string();
        db.upsert_bot_capability("bot-r2", "docs.write", &json!({ "allow": true }))
            .unwrap();
        let cap_state: String = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT receipt_state FROM bot_deliverables WHERE deliverable_id = ?1",
                    [&deliv_cap],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(cap_state, "INVALID");

        let (st_cap2, d_cap2) = create_draft("r2-cap-del-void").await;
        assert_eq!(st_cap2, StatusCode::ACCEPTED, "{d_cap2}");
        let deliv_cap2 = d_cap2["deliverableId"].as_str().unwrap().to_string();
        db.delete_bot_capability("bot-r2", "docs.write").unwrap();
        let cap_state2: String = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT receipt_state FROM bot_deliverables WHERE deliverable_id = ?1",
                    [&deliv_cap2],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(cap_state2, "INVALID");

        #[cfg(unix)]
        {
            let hardlinked = general_dir.join("hardlink.md");
            fs::hard_link(&source_doc, &hardlinked).unwrap();
            let hl_err = crate::project_materials::read_project_regular_file_no_follow(
                &general_dir,
                &data_dir,
                "hardlink.md",
                MAX_DOC_DRAFT_SOURCE_BYTES,
            );
            assert!(matches!(
                hl_err,
                Err(crate::project_materials::ProjectFileReadError::PermissionDenied)
            ));
            let _ = fs::remove_file(&hardlinked);

            let real_outside = dir.join("real-outside-data");
            fs::create_dir_all(&real_outside).unwrap();
            let sym_data = dir.join("symlinked-data");
            std::os::unix::fs::symlink(&real_outside, &sym_data).unwrap();
            let sym_err = write_doc_draft_artifact_new(&sym_data, "x.draft.md", b"nope");
            assert_eq!(sym_err, Err("draft_dir_invalid"));
            assert!(!real_outside.join("doc-drafts").exists());
        }

        let (st_sw1, d_sw1) = create_draft("r2-sweep-corrupt-1").await;
        let (st_sw2, d_sw2) = create_draft("r2-sweep-corrupt-2").await;
        let (st_sw3, d_sw3) = create_draft("r2-sweep-valid-3").await;
        assert_eq!(st_sw1, StatusCode::ACCEPTED);
        assert_eq!(st_sw2, StatusCode::ACCEPTED);
        assert_eq!(st_sw3, StatusCode::ACCEPTED);
        let sw3_aid = d_sw3["approvalId"].as_str().unwrap().to_string();
        let sw3_meta = db
            .lookup_document_draft_by_approval("bot-r2", &sw3_aid)
            .unwrap()
            .unwrap();
        let sw3_file = data_dir.join("doc-drafts").join(&sw3_meta.draft_rel_path);
        assert!(sw3_file.exists());
        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE bot_deliverables SET deliverable_id = '0000_corrupt_1', receipt_state = 'INVALID', validators_json = '{bad1' WHERE deliverable_id = ?1",
                [d_sw1["deliverableId"].as_str().unwrap()],
            )?;
            tx.execute(
                "UPDATE bot_deliverables SET deliverable_id = '0000_corrupt_2', receipt_state = 'INVALID', validators_json = '{bad2' WHERE deliverable_id = ?1",
                [d_sw2["deliverableId"].as_str().unwrap()],
            )?;
            tx.execute(
                "UPDATE bot_deliverables SET deliverable_id = 'zzzz_valid_3' WHERE deliverable_id = ?1",
                [&sw3_meta.deliverable_id],
            )?;
            tx.execute(
                "UPDATE bot_approvals SET created_at = 1, expires_at = 2 WHERE approval_id = ?1",
                [&sw3_aid],
            )?;
            Ok(())
        })
        .unwrap();
        let before_page = db.list_stale_doc_draft_rel_paths_page(None, 2).unwrap();
        assert!(before_page.rel_paths.is_empty());
        assert!(before_page.next_cursor.is_some());
        let swept = sweep_stale_doc_draft_artifacts_with_page_size(&db, &data_dir, 2).await;
        assert!(swept >= 1, "expected page past corrupted rows to be swept");
        assert!(!sw3_file.exists());
        let sw3_appr_status: String = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT status FROM bot_approvals WHERE approval_id = ?1",
                    [&sw3_aid],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(sw3_appr_status, "expired");

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn r3_sealed_epoch_race_mismatch_owner_retry_expiry_and_estop_sweep() {
        let dir = std::env::temp_dir().join(format!(
            "af-doc-drafts-r3-{}",
            af_desk_db::write::new_uuid()
        ));
        let data_dir = dir.join("data");
        let general_dir = dir.join("general-notes");
        fs::create_dir_all(&data_dir).unwrap();
        fs::create_dir_all(&general_dir).unwrap();
        fs::write(general_dir.join("note.md"), "R3 test content.\n").unwrap();

        let db = Arc::new(
            af_desk_db::DeskDb::open(
                &data_dir.join("agentflow.db"),
                Some(&af_desk_db::test_support::migrations_dir()),
            )
            .unwrap(),
        );
        let (general_proj, _) = db
            .create_project(&json!({
                "id": "proj-r3",
                "name": "R3 Notes",
                "path": general_dir,
                "projectMode": "general"
            }))
            .unwrap();
        db.create_bot(&json!({
            "botId": "bot-r3",
            "displayName": "R3 Writer",
            "slug": "r3-writer",
            "domain": "custom",
            "state": "active",
            "autonomyLevel": 1
        }))
        .unwrap();
        db.with_write_tx(|tx| {
            tx.execute(
                "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, title, provider, autonomy, status, cwd, created_at, updated_at) \
                 VALUES ('conv-r3', 'proj-r3', 'agent', 'owner', 'general', 'kr3', '{}', 'R3', 'test-provider', 'supervised', 'idle', '/tmp', '2026-12-29T00:00:00Z', '2026-12-29T00:00:00Z')",
                [],
            )?;
            Ok(())
        })
        .unwrap();

        let model_discovery = ModelDiscoveryCache::new(None);
        let b2 = Arc::new(Batch2State::default());
        let b3 = Arc::new(Batch3State::default());
        let b4 = Arc::new(Batch4State::default());
        let host_state = HostRuntimeState::new(HostMode::Normal);
        let ingress = IngressMode::Local;
        let call = |method: Method, path: String, actor: &str, body_bytes: Vec<u8>| {
            let db = Arc::clone(&db);
            let b2 = Arc::clone(&b2);
            let b3 = Arc::clone(&b3);
            let b4 = Arc::clone(&b4);
            let data_dir = data_dir.clone();
            let model_discovery = &model_discovery;
            let host_state = &host_state;
            let ingress = &ingress;
            let actor = actor.to_string();
            Box::pin(async move {
                let ctx = Batch3Context {
                    model_discovery,
                    db: &db,
                    b2: &b2,
                    state: &b3,
                    realtime: &b4,
                    data_dir: &data_dir,
                    host_state,
                    ingress_mode: ingress,
                    actor: &actor,
                    install_token: "tok",
                    version: "0.1.0",
                    port: 0,
                    csp_host: None,
                    skip_csp: true,
                    bearer_token: None,
                    raw_query: None,
                    body: &body_bytes,
                };
                let resp = match crate::routes_batch3::bots_platform::handle(&method, &path, &ctx)
                    .await
                {
                    Some(r) => r,
                    None => crate::routes_batch3::bot_approvals::try_handle(&method, &path, &ctx)
                        .await
                        .expect("route matched"),
                };
                let status = resp.status();
                let bytes = resp.into_body().collect().await.unwrap().to_bytes();
                let val: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
                (status, val)
            })
        };

        let create_draft = |cmid: &str| {
            call(
                Method::POST,
                "/bots/bot-r3/document-drafts".to_string(),
                "desktop_owner:local-human",
                json!({
                    "projectId": general_proj.id,
                    "conversationId": "conv-r3",
                    "clientMessageId": cmid,
                    "composition": "doc-stage1",
                    "operation": "review",
                    "documentId": "note.md",
                    "task": cmid
                })
                .to_string()
                .into_bytes(),
            )
        };

        let (st_seal_src, d_seal) = create_draft("r3-sealed-epoch-race").await;
        assert_eq!(st_seal_src, StatusCode::ACCEPTED, "{d_seal}");
        let aid_seal = d_seal["approvalId"].as_str().unwrap().to_string();
        let meta_seal = db
            .lookup_document_draft_by_approval("bot-r3", &aid_seal)
            .unwrap()
            .unwrap();
        let sealed_file = data_dir.join("doc-drafts").join(&meta_seal.draft_rel_path);
        assert!(sealed_file.exists());
        let (st_sealed, sealed_val) = call(
            Method::POST,
            format!("/bots/bot-r3/approvals/{aid_seal}/execute"),
            "desktop_owner:local-human",
            json!({ "decision": "approve" }).to_string().into_bytes(),
        )
        .await;
        assert_eq!(st_sealed, StatusCode::OK, "{sealed_val}");
        assert_eq!(sealed_val["receiptState"], "SEALED");
        db.upsert_bot_capability("bot-r3", "docs.review", &json!({ "allow": true }))
            .unwrap();
        let db_race_err =
            db.seal_document_draft_approval(&af_desk_db::write_bots::SealDocumentDraftInput {
                bot_id: "bot-r3",
                approval_id: &aid_seal,
                run_id: None,
                step_id: None,
                expected_payload_sha256: None,
                expected_policy_epoch: None,
                channel: None,
                actor: "desktop_owner:local-human",
                caller_is_owner: true,
                expected_project_path: &general_proj.path,
                verified_source_sha256: &meta_seal.source_sha256,
                verified_draft_sha256: &meta_seal.draft_sha256,
            });
        assert!(
            matches!(
                db_race_err,
                Err(af_desk_db::DbError::Conflict {
                    code: "approval_already_consumed",
                    ..
                })
            ),
            "{db_race_err:?}"
        );
        let (st_replay_exec, replay_exec_val) = call(
            Method::POST,
            format!("/bots/bot-r3/approvals/{aid_seal}/execute"),
            "desktop_owner:local-human",
            json!({ "decision": "approve" }).to_string().into_bytes(),
        )
        .await;
        assert_eq!(st_replay_exec, StatusCode::CONFLICT, "{replay_exec_val}");
        assert_eq!(
            replay_exec_val["error"]["code"],
            "deliverable_not_validated"
        );
        assert!(sealed_file.exists());
        let sealed_state: String = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT receipt_state FROM bot_deliverables WHERE deliverable_id = ?1",
                    [&meta_seal.deliverable_id],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(sealed_state, "SEALED");

        let (st_mm, d_mm) = create_draft("r3-mismatch").await;
        assert_eq!(st_mm, StatusCode::ACCEPTED, "{d_mm}");
        let aid_mm = d_mm["approvalId"].as_str().unwrap().to_string();
        let deliv_mm = d_mm["deliverableId"].as_str().unwrap().to_string();
        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE bot_deliverables SET external_effect_ref = 'not_doc_draft:broken' WHERE deliverable_id = ?1",
                [&deliv_mm],
            )?;
            Ok(())
        })
        .unwrap();
        for (path, body) in [
            (
                format!("/bots/bot-r3/approvals/{aid_mm}/execute"),
                json!({ "decision": "approve" }),
            ),
            (
                format!("/bots/bot-r3/approvals/{aid_mm}/approve"),
                json!({}),
            ),
            (format!("/bots/bot-r3/approvals/{aid_mm}/deny"), json!({})),
        ] {
            let (st_no, val_no) = call(
                Method::POST,
                path,
                "mobile:standard:phone-1",
                body.to_string().into_bytes(),
            )
            .await;
            assert_eq!(st_no, StatusCode::FORBIDDEN, "{val_no}");
            assert_eq!(val_no["error"]["code"], "owner_required");
        }
        let (st_owner_deny_mm, val_owner_deny_mm) = call(
            Method::POST,
            format!("/bots/bot-r3/approvals/{aid_mm}/deny"),
            "desktop_owner:local-human",
            json!({}).to_string().into_bytes(),
        )
        .await;
        assert_eq!(st_owner_deny_mm, StatusCode::OK, "{val_owner_deny_mm}");
        assert_eq!(val_owner_deny_mm["status"], "denied");

        let (st_mm2, d_mm2) = create_draft("r3-mismatch-mutated-class").await;
        assert_eq!(st_mm2, StatusCode::ACCEPTED, "{d_mm2}");
        let aid_mm2 = d_mm2["approvalId"].as_str().unwrap().to_string();
        let deliv_mm2 = d_mm2["deliverableId"].as_str().unwrap().to_string();
        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE bot_approvals SET action_class = 'write_external', action_id = 'mismatched-action' WHERE approval_id = ?1",
                [&aid_mm2],
            )?;
            Ok(())
        })
        .unwrap();
        let (st_no_mm2, val_no_mm2) = call(
            Method::POST,
            format!("/bots/bot-r3/approvals/{aid_mm2}/deny"),
            "mobile:standard:phone-1",
            json!({}).to_string().into_bytes(),
        )
        .await;
        assert_eq!(st_no_mm2, StatusCode::FORBIDDEN, "{val_no_mm2}");
        assert_eq!(val_no_mm2["error"]["code"], "owner_required");
        let (st_owner_deny_mm2, val_owner_deny_mm2) = call(
            Method::POST,
            format!("/bots/bot-r3/approvals/{aid_mm2}/deny"),
            "desktop_owner:local-human",
            json!({}).to_string().into_bytes(),
        )
        .await;
        assert_eq!(st_owner_deny_mm2, StatusCode::OK, "{val_owner_deny_mm2}");
        assert_eq!(val_owner_deny_mm2["status"], "denied");
        let mm2_receipt_state: String = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT receipt_state FROM bot_deliverables WHERE deliverable_id = ?1",
                    [&deliv_mm2],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(mm2_receipt_state, "INVALID");

        let (st_exp, d_exp) = create_draft("r3-retry-expiry").await;
        assert_eq!(st_exp, StatusCode::ACCEPTED, "{d_exp}");
        let aid_exp = d_exp["approvalId"].as_str().unwrap().to_string();
        let meta_exp = db
            .lookup_document_draft_by_approval("bot-r3", &aid_exp)
            .unwrap()
            .unwrap();
        let exp_file = data_dir.join("doc-drafts").join(&meta_exp.draft_rel_path);
        assert!(exp_file.exists());
        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE bot_approvals SET created_at = 1, expires_at = 2 WHERE approval_id = ?1",
                [&aid_exp],
            )?;
            Ok(())
        })
        .unwrap();
        let (st_retry_exp, retry_exp_val) = create_draft("r3-retry-expiry").await;
        assert_eq!(st_retry_exp, StatusCode::ACCEPTED, "{retry_exp_val}");
        assert_eq!(retry_exp_val["status"], "expired");
        let (exp_appr_st, exp_deliv_st, exp_run_st): (String, String, String) = db
            .with_conn(|conn| {
                let a = conn.query_row(
                    "SELECT status FROM bot_approvals WHERE approval_id = ?1",
                    [&aid_exp],
                    |r| r.get(0),
                )?;
                let d = conn.query_row(
                    "SELECT receipt_state FROM bot_deliverables WHERE deliverable_id = ?1",
                    [&meta_exp.deliverable_id],
                    |r| r.get(0),
                )?;
                let r = conn.query_row(
                    "SELECT state FROM bot_runs WHERE run_id = ?1",
                    [&meta_exp.run_id],
                    |r| r.get(0),
                )?;
                Ok((a, d, r))
            })
            .unwrap();
        assert_eq!(exp_appr_st, "expired");
        assert_eq!(exp_deliv_st, "INVALID");
        assert_eq!(exp_run_st, "CANCELLED");
        assert!(!exp_file.exists());

        let (st_mob, d_mob) = create_draft("r3-mobile-precheck").await;
        assert_eq!(st_mob, StatusCode::ACCEPTED, "{d_mob}");
        let aid_mob = d_mob["approvalId"].as_str().unwrap().to_string();
        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE bot_approvals SET action_class = 'write_external' WHERE approval_id = ?1",
                [&aid_mob],
            )?;
            Ok(())
        })
        .unwrap();
        let (mob_sha, mob_ep): (String, i64) = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT payload_sha256, policy_epoch FROM bot_approvals WHERE approval_id = ?1",
                    [&aid_mob],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?)
            })
            .unwrap();
        let ticket_id = "tk-r3-doc-draft";
        let mac = "b".repeat(64);
        db.with_write_tx(|tx| {
            tx.execute(
                "INSERT INTO action_tickets \
                 (ticket_id, card_id, approval_id, action, payload_sha256, bot_id, \
                  policy_epoch, channel, device_binding, exp, nonce, mac, status) \
                 VALUES (?1, 'card-r3', ?2, 'approve', ?3, 'bot-r3', ?4, 'desktop', 'mobile:standard:phone-1', 9999999999999, 'nonce-r3', ?5, 'pending')",
                af_desk_db::rusqlite::params![ticket_id, &aid_mob, &mob_sha, mob_ep, &mac],
            )?;
            Ok(())
        })
        .unwrap();
        let mob_body = json!({ "ticket": { "ticketId": ticket_id } });
        let mob_ctx = Batch3Context {
            model_discovery: &model_discovery,
            db: &db,
            b2: &b2,
            state: &b3,
            realtime: &b4,
            data_dir: &data_dir,
            host_state: &host_state,
            ingress_mode: &ingress,
            actor: "mobile:standard:phone-1",
            install_token: "tok",
            version: "0.1.0",
            port: 0,
            csp_host: None,
            skip_csp: true,
            bearer_token: None,
            raw_query: None,
            body: b"{}",
        };
        let mob_err = crate::routes_batch3::mobile_parity::verify_mobile_ticket_dispatch_biometric(
            &mob_ctx, &mob_body,
        )
        .await
        .expect_err("doc_draft ticket must be rejected by mobile pre-check");
        assert_eq!(mob_err.status(), StatusCode::FORBIDDEN);
        let mob_err_bytes = mob_err.into_body().collect().await.unwrap().to_bytes();
        let mob_err_json: Value = serde_json::from_slice(&mob_err_bytes).unwrap();
        assert_eq!(mob_err_json["error"]["code"], "owner_required");

        let (st_es, d_es) = create_draft("r3-desktop-estop").await;
        assert_eq!(st_es, StatusCode::ACCEPTED, "{d_es}");
        let aid_es = d_es["approvalId"].as_str().unwrap().to_string();
        let meta_es = db
            .lookup_document_draft_by_approval("bot-r3", &aid_es)
            .unwrap()
            .unwrap();
        let es_file = data_dir.join("doc-drafts").join(&meta_es.draft_rel_path);
        assert!(es_file.exists());
        let (st_estop, estop_val) = call(
            Method::POST,
            "/estop".to_string(),
            "desktop_owner:local-human",
            json!({ "active": true }).to_string().into_bytes(),
        )
        .await;
        assert_eq!(st_estop, StatusCode::OK, "{estop_val}");
        assert!(!es_file.exists());
        assert!(sealed_file.exists());

        let _ = fs::remove_dir_all(&dir);
    }
}
