use std::path::{Path, PathBuf};

pub fn is_agy_dir_initialized(dir: &Path) -> bool {
    dir.is_dir() && (dir.join("settings.json").exists() || dir.join("installation_id").exists())
}

pub fn resolve_default_agy_dir(home_dir: &Path) -> PathBuf {
    let candidate = home_dir.join(".gemini").join("antigravity-cli");
    if is_agy_dir_initialized(&candidate) {
        return candidate;
    }
    candidate
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    #[test]
    fn tests_may_inspect_temp_fixture_dirs() {
        let _ = fs::read_to_string(Path::new(".gemini/antigravity-cli/settings.json"));
    }
}
