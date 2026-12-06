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

pub fn cfg_test_comma_arm_does_not_mask_prod_arm(p: Provider) -> &'static str {
    match p {
        #[cfg(test)]
        Provider::Fake => "ok",
        Provider::Agy => "--worker",
    }
}
