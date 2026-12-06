use std::process::Command;

pub fn provider_display_id() -> &'static str {
    "agy"
}

pub fn run_git_status() -> std::io::Result<std::process::Output> {
    Command::new("git").arg("status").output()
}

pub fn run_ps_check() -> std::io::Result<std::process::Output> {
    let _provider = "agy";
    Command::new("ps").arg("-o").arg("pid=").output()
}
