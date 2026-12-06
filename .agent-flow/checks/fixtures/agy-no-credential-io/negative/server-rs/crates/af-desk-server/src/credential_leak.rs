use std::fs::{
    self, File, OpenOptions, ReadDir, copy, exists, metadata, read_to_string, rename,
    symlink_metadata,
};
use std::path::{Path, PathBuf};

fn agy_home_helper(home: &Path) -> PathBuf {
    home.join(".gemini").join("antigravity-cli")
}

pub fn read_agy_credentials(home: &Path) -> std::io::Result<String> {
    read_to_string(agy_home_helper(home).join("oauth_creds.json"))
}

pub fn copy_agy_credentials(home: &Path, dst: &Path) -> std::io::Result<u64> {
    let src = home.join(".gemini/antigravity-cli/credentials.json");
    copy(src, dst)
}

pub fn rename_agy_credentials(home: &Path, dst: &Path) -> std::io::Result<()> {
    let src = home.join(".config/agy/token");
    rename(src, dst)
}

pub fn open_agy_credentials_via_file_options(home: &Path) -> std::io::Result<File> {
    let p = home.join(".gemini/antigravity-cli/oauth_creds.json");
    File::options().read(true).open(p)
}

pub fn open_agy_credentials_via_open_options(home: &Path) -> std::io::Result<File> {
    let p = home.join(".gemini/antigravity-cli/oauth_creds.json");
    OpenOptions::new().read(true).open(p)
}

pub fn list_agy_dir_via_method(home: &Path) -> std::io::Result<ReadDir> {
    let p = home.join(".gemini").join("antigravity-cli");
    p.read_dir()
}

pub fn read_agy_link_via_method(home: &Path) -> std::io::Result<PathBuf> {
    let p = home.join(".gemini").join("antigravity-cli");
    p.read_link()
}

pub fn probe_agy_dir_via_variable_exists(home: &Path) -> bool {
    let p = home.join(".gemini/antigravity-cli/oauth_creds.json");
    p.exists()
}

pub fn probe_agy_dir_via_fs_exists(home: &Path) -> std::io::Result<bool> {
    let p = home.join(".gemini/antigravity-cli/oauth_creds.json");
    exists(p)
}

pub fn probe_agy_dir_via_metadata(home: &Path) -> std::io::Result<fs::Metadata> {
    let p = home.join(".gemini/antigravity-cli/oauth_creds.json");
    metadata(p)
}

pub fn probe_agy_dir_via_symlink_metadata(home: &Path) -> std::io::Result<fs::Metadata> {
    let p = home.join(".gemini/antigravity-cli/oauth_creds.json");
    symlink_metadata(p)
}

pub fn probe_agy_dir_via_is_dir(home: &Path) -> bool {
    let p = home.join(".gemini/antigravity-cli");
    p.is_dir()
}
