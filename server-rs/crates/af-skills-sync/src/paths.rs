use std::path::{Path, PathBuf};

pub const CONFIG_FILE: &str = "skills-sync.json";

#[derive(Debug, Clone)]
pub struct CachePaths {
    data_dir: PathBuf,
    root: PathBuf,
}

impl CachePaths {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            data_dir: data_dir.to_path_buf(),
            root: data_dir.join("skills-cache"),
        }
    }

    pub fn config_file(&self) -> PathBuf {
        self.data_dir.join(CONFIG_FILE)
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn state_file(&self) -> PathBuf {
        self.root.join("state.json")
    }

    pub fn cas_file(&self, sha256: &str) -> PathBuf {
        self.root.join("cas").join("sha256").join(sha256)
    }

    pub fn staging_dir(&self) -> PathBuf {
        self.root.join("staging")
    }

    pub fn release_dir(&self, name: &str, version: &str) -> PathBuf {
        self.root.join("releases").join(name).join(version)
    }

    pub fn release_envelope(&self, name: &str, version: &str) -> PathBuf {
        self.root
            .join("releases")
            .join(name)
            .join(format!("{version}.json"))
    }
}
