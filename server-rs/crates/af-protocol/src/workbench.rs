use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreFilesRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub index: Option<u64>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub paths: Vec<String>,
}

impl RestoreFilesRequest {
    pub fn for_session_baseline(paths: Vec<String>) -> Self {
        Self {
            turn_id: None,
            index: Some(0),
            paths,
        }
    }

    pub fn for_turn(turn_id: String, paths: Vec<String>) -> Self {
        Self {
            turn_id: Some(turn_id),
            index: None,
            paths,
        }
    }

    pub fn is_valid(&self) -> bool {
        let target_valid = match (&self.turn_id, self.index) {
            (Some(tid), None) => !tid.trim().is_empty(),
            (None, Some(idx)) => idx <= i64::MAX as u64,
            _ => false,
        };
        target_valid && self.paths.iter().all(|p| !p.trim().is_empty())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreFilesResponse {
    pub index: u64,
    #[serde(default)]
    pub restored: Vec<String>,
    #[serde(default)]
    pub deleted: Vec<String>,
    #[serde(default)]
    pub lesson_capture_failed: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restore_files_request_rejects_blank_turn_id_and_i64_overflow() {
        assert!(RestoreFilesRequest::for_session_baseline(vec!["src/a.rs".into()]).is_valid());
        assert!(RestoreFilesRequest::for_turn("t-1".into(), vec!["src/a.rs".into()]).is_valid());
        assert!(!RestoreFilesRequest::for_turn("   ".into(), vec!["src/a.rs".into()]).is_valid());
        assert!(
            !RestoreFilesRequest {
                turn_id: None,
                index: Some((i64::MAX as u64) + 1),
                paths: vec!["src/a.rs".into()],
            }
            .is_valid()
        );
        assert!(
            !RestoreFilesRequest {
                turn_id: Some("t-1".into()),
                index: Some(0),
                paths: vec![],
            }
            .is_valid()
        );
        assert!(
            !RestoreFilesRequest {
                turn_id: None,
                index: None,
                paths: vec![],
            }
            .is_valid()
        );
        assert!(!RestoreFilesRequest::for_session_baseline(vec!["  ".into()]).is_valid());
    }
}
