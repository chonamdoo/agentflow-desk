pub fn build_acp_args() -> Vec<&'static str> {
    vec!["acp", "--stdio", "--process-per-session", "--sandbox"]
}

#[cfg(test)]
mod tests {
    #[test]
    fn tests_may_assert_against_forbidden_flag_names() {
        let args = ["acp", "--stdio"];
        assert!(!args.contains(&"--override_user_agent_name"));
    }
}
