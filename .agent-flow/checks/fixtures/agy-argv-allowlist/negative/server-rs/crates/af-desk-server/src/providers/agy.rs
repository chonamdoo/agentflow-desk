pub fn forbidden_flags() -> [&'static str; 8] {
    [
        "--dangerously-skip-permissions",
        "--override_user_agent_name",
        "--cloud_code_endpoint",
        "--use_stubby_auth",
        "--worker",
        "--remote-agent",
        "--remote-control",
        "--json-schema",
    ]
}
