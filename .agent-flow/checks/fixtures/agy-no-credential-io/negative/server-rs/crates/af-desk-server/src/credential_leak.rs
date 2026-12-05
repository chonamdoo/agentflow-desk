use std::fs;
use std::path::Path;
use std::process::Command;

pub fn read_agy_credentials(home: &Path) -> std::io::Result<String> {
    let creds = home
        .join(".gemini")
        .join("antigravity-cli")
        .join("oauth_creds.json");
    fs::read_to_string(creds)
}

pub fn copy_agy_credentials(home: &Path, dst: &Path) -> std::io::Result<u64> {
    let src = home.join(".gemini/antigravity-cli/credentials.json");
    fs::copy(src, dst)
}

pub fn rename_agy_credentials(home: &Path, dst: &Path) -> std::io::Result<()> {
    let src = home.join(".gemini").join("antigravity-cli").join("token");
    fs::rename(src, dst)
}

pub fn probe_agy_dir_outside_allowlist(home: &Path) -> bool {
    home.join(".gemini")
        .join("antigravity-cli")
        .join("oauth_creds.json")
        .exists()
}

pub fn probe_keychain_cli() -> std::io::Result<std::process::Output> {
    Command::new("security")
        .args(["find-generic-password", "-s", "antigravity"])
        .output()
}

pub fn probe_keychain_api() -> Option<Vec<u8>> {
    security_framework::passwords::get_generic_password("antigravity", "default").ok()
}
