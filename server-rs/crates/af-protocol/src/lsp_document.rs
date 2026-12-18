use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LspDocumentIdentity {
    pub language: String,
    pub worktree_root: String,
    pub path: String,
    pub pid: u32,
    pub document_version: i64,
    pub content_sha256: String,
}

impl LspDocumentIdentity {
    pub fn is_well_formed(&self) -> bool {
        self.pid != 0
            && self.document_version >= 1
            && self.content_sha256.len() == 64
            && self
                .content_sha256
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    }
}
