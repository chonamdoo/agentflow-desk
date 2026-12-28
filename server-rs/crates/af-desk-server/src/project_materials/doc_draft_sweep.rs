use std::path::{Component, Path};
use std::sync::Arc;

use crate::http_primitives::run_db;

const STALE_DOC_DRAFT_SWEEP_PAGE_SIZE: usize = 100;

pub fn open_doc_drafts_root_no_follow(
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

pub fn safe_doc_draft_filename(raw: &str) -> Option<&Path> {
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

pub fn remove_doc_draft_artifact_best_effort(data_dir: &Path, draft_rel_path: &str) {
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

pub async fn sweep_stale_doc_draft_artifacts_with_page_size(
    db: &Arc<af_desk_db::DeskDb>,
    data_dir: &Path,
    page_size: usize,
) -> usize {
    sweep_stale_doc_draft_artifacts_max_pages(db, data_dir, page_size, None).await
}

pub async fn sweep_stale_doc_draft_artifacts_request_budget(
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
