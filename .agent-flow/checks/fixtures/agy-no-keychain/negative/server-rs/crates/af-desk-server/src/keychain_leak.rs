use std::process::Command;

pub fn probe_keychain_cli() -> std::io::Result<std::process::Output> {
    Command::new("security")
        .args(["find-generic-password", "-s", "antigravity"])
        .output()
}

pub fn probe_secret_tool_cli() -> std::io::Result<std::process::Output> {
    Command::new("secret-tool")
        .args(["lookup", "service", "antigravity"])
        .output()
}

pub fn probe_keychain_api() -> Option<Vec<u8>> {
    security_framework::passwords::get_generic_password("antigravity", "default").ok()
}
