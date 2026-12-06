use std::path::Path;
use std::process::Command;

pub const AGY_ACP_ARGS: [&str; 3] = ["acp", "--stdio", "--process-per-session"];

pub struct InstallHint {
    pub command: &'static str,
    pub docs_url: Option<&'static str>,
}

pub fn install_hint() -> InstallHint {
    InstallHint {
        command: "curl -fsSL https://antigravity.google/install.sh | sh",
        docs_url: Some("https://antigravity.google/docs/getting-started"),
    }
}

pub fn discover_models(bin_path: &Path) -> std::io::Result<std::process::Output> {
    Command::new(bin_path).arg("models").output()
}

pub fn probe_usage(bin_path: &Path) -> std::io::Result<std::process::Output> {
    Command::new(bin_path).args(["usage", "--json"]).output()
}
