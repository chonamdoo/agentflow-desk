use std::process::Command;

pub fn spawn_agy_outside_allowlist() -> std::io::Result<std::process::Output> {
    Command::new("agy").args(["acp", "--stdio"]).output()
}

pub fn spawn_agy_via_variable() -> std::io::Result<std::process::Output> {
    let bin = "/usr/local/bin/agy";
    Command::new(bin).arg("--version").output()
}

pub fn spawn_agy_via_sudo_wrapper() -> std::io::Result<std::process::Output> {
    Command::new("sudo").args(["agy", "acp"]).output()
}

pub fn smuggle_acp_session_transport() -> TurnTransport {
    TurnTransport::AcpSession {
        spawn: ProcessSpec::default(),
        plan: Box::new(plan),
    }
}
