use std::path::Path;
use std::process::Command;

pub fn build_acp_args() -> Vec<&'static str> {
    vec!["acp", "--stdio", "--process-per-session", "--sandbox"]
}

pub fn discover_models(bin_path: &Path) -> std::io::Result<std::process::Output> {
    Command::new(bin_path).arg("models").output()
}

pub fn probe_usage(bin_path: &Path) -> std::io::Result<std::process::Output> {
    Command::new(bin_path).args(["usage", "--json"]).output()
}

#[cfg(test)]
mod tests {
    #[test]
    fn tests_may_assert_against_forbidden_flag_names() {
        let args = ["acp", "--stdio"];
        assert!(!args.contains(&"--override_user_agent_name"));
    }
}
