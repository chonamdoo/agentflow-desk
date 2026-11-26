use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::validate_binding_path;
use crate::error::DeskError;

/// Non-secret slot-to-`ptyId` binding persisted for client restarts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PtyBinding {
    pub pty_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct PtyBindingFile {
    version: u32,
    slots: BTreeMap<String, PtyBinding>,
}

impl Default for PtyBindingFile {
    fn default() -> Self {
        Self {
            version: 1,
            slots: BTreeMap::new(),
        }
    }
}

/// Client-side atomic store mapping UI slots to existing runner `ptyId`s.
#[derive(Debug, Clone)]
pub struct PtyBindingStore {
    path: PathBuf,
}

impl PtyBindingStore {
    /// Opens or prepares a binding store at an explicit non-ledger path.
    pub fn new(path: impl Into<PathBuf>) -> Result<Self, DeskError> {
        let candidate = path.into();
        validate_binding_path(&candidate)?;
        Ok(Self { path: candidate })
    }

    /// Path to the JSON binding file on disk.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Reads the current `ptyId` binding for a slot, if present.
    pub fn get(&self, slot: &str) -> Result<Option<PtyBinding>, DeskError> {
        let data = self.read_file()?;
        Ok(data.slots.get(slot).cloned())
    }

    /// Returns all stored slot bindings.
    pub fn list(&self) -> Result<BTreeMap<String, PtyBinding>, DeskError> {
        let data = self.read_file()?;
        Ok(data.slots)
    }

    /// Atomically binds `slot` to `binding`.
    pub fn set(&self, slot: impl Into<String>, binding: PtyBinding) -> Result<(), DeskError> {
        let slot_key = slot.into();
        if slot_key.trim().is_empty() {
            return Err(DeskError::InvalidConfig(
                "slot key must not be empty".to_string(),
            ));
        }
        if binding.pty_id.trim().is_empty() {
            return Err(DeskError::InvalidConfig(
                "pty_id must not be empty".to_string(),
            ));
        }
        let mut data = self.read_file()?;
        data.slots.insert(slot_key, binding);
        self.write_file(&data)
    }

    /// Atomically removes a slot binding if present.
    pub fn remove(&self, slot: &str) -> Result<bool, DeskError> {
        let mut data = self.read_file()?;
        let removed = data.slots.remove(slot).is_some();
        if removed {
            self.write_file(&data)?;
        }
        Ok(removed)
    }

    fn read_file(&self) -> Result<PtyBindingFile, DeskError> {
        match fs::read_to_string(&self.path) {
            Ok(raw) => {
                if raw.trim().is_empty() {
                    return Ok(PtyBindingFile::default());
                }
                let parsed: PtyBindingFile = serde_json::from_str(&raw)?;
                Ok(parsed)
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(PtyBindingFile::default()),
            Err(err) => Err(DeskError::Io(err)),
        }
    }

    fn write_file(&self, data: &PtyBindingFile) -> Result<(), DeskError> {
        if let Some(parent) = self.path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        let encoded = serde_json::to_vec_pretty(data)?;
        let pid = std::process::id();
        let file_name = self
            .path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("pty-bindings.json");
        let tmp_path = self.path.with_file_name(format!(".{file_name}.{pid}.tmp"));

        let mut file = OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .open(&tmp_path)?;
        file.write_all(&encoded)?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp_path, &self.path)?;
        Ok(())
    }
}
