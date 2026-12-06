use std::fs;
use std::path::{Path, PathBuf};

pub fn is_agy_dir_initialized(dir: &Path) -> bool {
    dir.is_dir() && (dir.join("settings.json").exists() || dir.join("installation_id").exists())
}

pub fn resolve_agy_account_env(home_dir: &Path) -> PathBuf {
    let candidates = [home_dir.join(".gemini").join("antigravity-cli")];
    if let Some(existing) = candidates.iter().find(|cand| cand.is_dir()) {
        return existing.clone();
    }
    home_dir.join(".gemini").join("antigravity-cli")
}

pub fn read_ignore_file(repo: &Path) -> std::io::Result<String> {
    fs::read_to_string(repo.join(".geminiignore"))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    #[test]
    fn tests_may_probe_nonexistence_in_tempdir() {
        let home = Path::new("/tmp/fake-home");
        assert!(!home.join(".gemini").exists());
    }
}
