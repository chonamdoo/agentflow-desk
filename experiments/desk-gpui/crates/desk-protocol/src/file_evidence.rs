use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;

const MAX_RECORDS: usize = 64;
const MAX_PATH_BYTES: usize = 4096;
const MAX_PATCH_BYTES: usize = 4096;
const MAX_TOTAL_PATCH_BYTES: usize = 16_384;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum FileAction {
    Read,
    Edit,
    Add,
    Delete,
    Rename,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum FileState {
    Requested,
    Proposed,
    Applied,
    Reported,
    Failed,
    Read,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileActivity {
    pub path: Arc<str>,
    pub action: FileAction,
    pub state: FileState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub patch: Option<Arc<str>>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub patch_truncated: bool,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct FileEvidence {
    files: Vec<FileActivity>,
    pub truncated: bool,
}

impl FileEvidence {
    pub fn files(&self) -> &[FileActivity] {
        &self.files
    }

    pub(crate) fn from_item(item: &Value) -> Option<Arc<Self>> {
        let value = item.get("fileEvidence")?;
        let records = value.get("files")?.as_array()?;
        let mut truncated = records.len() > MAX_RECORDS || value.get("truncated")?.as_bool()?;
        let mut remaining = MAX_TOTAL_PATCH_BYTES;
        let mut files = Vec::with_capacity(records.len().min(MAX_RECORDS));
        for record in records.iter().take(MAX_RECORDS) {
            let parsed = (|| {
                let path = record.get("path")?.as_str()?;
                if path.is_empty() || path.len() > MAX_PATH_BYTES || path.trim().is_empty() {
                    return None;
                }
                let action = FileAction::deserialize(record.get("action")?).ok()?;
                let state = FileState::deserialize(record.get("state")?).ok()?;
                let mut patch_truncated =
                    record.get("patchTruncated").and_then(Value::as_bool) == Some(true);
                let patch = record.get("patch").and_then(Value::as_str).map(|text| {
                    let limit =
                        text.floor_char_boundary(text.len().min(remaining).min(MAX_PATCH_BYTES));
                    patch_truncated |= limit < text.len();
                    remaining -= limit;
                    Arc::from(&text[..limit])
                });
                Some(FileActivity {
                    path: Arc::from(path),
                    action,
                    state,
                    patch,
                    patch_truncated,
                })
            })();
            if let Some(activity) = parsed {
                files.push(activity);
            } else {
                truncated = true;
            }
        }
        Some(Arc::new(Self { files, truncated }))
    }
}
