use std::process::Command;

pub fn check_git_version() -> std::io::Result<std::process::Output> {
    Command::new("git").arg("--version").output()
}
