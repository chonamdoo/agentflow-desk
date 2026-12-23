use std::collections::HashMap;

use desk_protocol::{AgentConfigFileContent, WriteAgentConfigFileRequest};

use super::{AgentConfigPane, seeded_buf};
use crate::composer::ComposerBuffer;

pub(super) const FILE_NOT_READ: &str =
    "파일을 읽지 못해 저장하지 않았습니다. 목록에서 파일을 다시 눌러 주세요.";

#[derive(PartialEq, Eq, Hash)]
struct FileKey {
    server: Option<String>,
    project: Option<String>,
    root: String,
    path: String,
}

#[derive(Default)]
pub(super) struct UnsavedFiles(HashMap<FileKey, (AgentConfigFileContent, ComposerBuffer)>);

impl AgentConfigPane {
    fn unsaved_key(&self, project: Option<&str>, root: &str, path: &str) -> FileKey {
        FileKey {
            server: self
                .current_client()
                .ok()
                .map(|client| client.config().base_url().to_string()),
            project: project.filter(|_| root == "project").map(str::to_string),
            root: root.to_string(),
            path: path.to_string(),
        }
    }

    pub(super) fn has_unsaved_text(&self) -> bool {
        self.loaded_file
            .as_ref()
            .is_some_and(|file| file.content != self.file_draft.text())
    }

    pub(crate) fn close_file(&mut self) {
        let unsaved = self.has_unsaved_text();
        let draft = std::mem::replace(&mut self.file_draft, ComposerBuffer::new());
        let selected = self.selected_file.take();
        if let (true, Some(file), Some((root, path))) = (unsaved, self.loaded_file.take(), selected)
        {
            let key = self.unsaved_key(self.selected_project_id.as_deref(), &root, &path);
            self.unsaved_files.0.insert(key, (file, draft));
        }
        self.loaded_file = None;
        self.file_diff = None;
    }

    pub(super) fn bring_back_unsaved_text(&mut self, root: &str, path: &str) -> bool {
        let key = self.unsaved_key(self.selected_project_id.as_deref(), root, path);
        let Some((file, draft)) = self.unsaved_files.0.remove(&key) else {
            return false;
        };
        self.loaded_file = Some(file);
        self.file_draft = draft;
        true
    }

    pub(super) fn has_kept_text(&self, root: &str, path: &str) -> bool {
        !self.unsaved_files.0.is_empty()
            && self.unsaved_files.0.contains_key(&self.unsaved_key(
                self.selected_project_id.as_deref(),
                root,
                path,
            ))
    }

    pub(super) fn is_open(&self, project: Option<&str>, root: &str, path: &str) -> bool {
        self.selected_project_id.as_deref() == project
            && self
                .selected_file
                .as_ref()
                .is_some_and(|(open_root, open_path)| open_root == root && open_path == path)
    }

    pub(super) fn file_was_read(&mut self, file: AgentConfigFileContent) {
        if !self.has_unsaved_text() {
            self.file_draft = seeded_buf(&file.content);
            self.loaded_file = Some(file);
        }
    }

    pub(super) fn file_was_saved(&mut self, saved: &WriteAgentConfigFileRequest, sha256: &str) {
        let project = saved.project_id.as_deref();
        let file = AgentConfigFileContent {
            root: saved.root.clone(),
            path: saved.path.clone(),
            exists: true,
            is_default: false,
            content: saved.content.clone(),
            sha256: sha256.to_string(),
        };
        if self.is_open(project, &saved.root, &saved.path) {
            self.loaded_file = Some(file);
            return;
        }
        let key = self.unsaved_key(project, &saved.root, &saved.path);
        if let Some((_, draft)) = self.unsaved_files.0.remove(&key)
            && draft.text() != saved.content
        {
            self.unsaved_files.0.insert(key, (file, draft));
        }
    }

    pub(super) fn file_was_deleted(&mut self, project: Option<&str>, root: &str, path: &str) {
        if self.is_open(project, root, path) {
            self.selected_file = None;
            self.loaded_file = None;
            self.file_diff = None;
            self.file_draft.clear();
            self.reset_editor_scroll();
        }
        let key = self.unsaved_key(project, root, path);
        self.unsaved_files.0.remove(&key);
    }
}
