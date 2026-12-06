pub fn check_exec_args(provider: SupportedProvider, tok: &str) -> bool {
    match provider {
        SupportedProvider::Claude => {
            let matched = tok == "--dangerously-skip-permissions";
            matched
        }
        SupportedProvider::Agy => false,
    }
}
