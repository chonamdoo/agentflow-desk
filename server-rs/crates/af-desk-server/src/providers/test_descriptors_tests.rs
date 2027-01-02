use super::*;

pub(crate) static SYNTHETIC_DESCRIPTOR: ProviderDescriptor = ProviderDescriptor {
    id: "synthetic",
    aliases: &[],
    cli_sync: None,
    config_root: Some(ConfigRootSpec {
        dir: ".synthetic",
        blocked_files: &["synthetic-login.json"],
        editable_files: &[],
        write_root: ConfigWriteRoot::Home,
    }),
    team: crate::providers::team_records::TeamSpec::NONE,
    login_store: Some(LoginStoreSpec {
        home_dirs: &[".synthetic-store", ".config/synthetic"],
        files: &["synthetic-store.json"],
        data_dirs: &["synthetic-gated"],
    }),
    account_env: AccountEnvSpec {
        catalog_env_prefixes: &["SYNTHETIC_"],
        profile_dir: ProfileDirEnv::Custom("SYNTHETIC_HOME"),
        isolated_extra_env: &[],
        subscription_env_removals: &["SYNTHETIC_OAUTH_TOKEN"],
        isolated_only_subscription_removals: &["SYNTHETIC_ISOLATED_TOKEN"],
        subscription_guard: SubscriptionGuard::Off,
        api_key: ApiKeyEnv {
            api_key_var: "SYNTHETIC_API_KEY",
            base_url_var: Some("SYNTHETIC_BASE_URL"),
            clear_vars_without_endpoint: &["SYNTHETIC_API_BASE"],
            always_clear_vars: &["SYNTHETIC_ALT_KEY"],
        },
    },
    ..<CodexAdapter as ProviderAdapter>::DESCRIPTOR
};

pub static LOCAL_DESCRIPTOR: ProviderDescriptor = ProviderDescriptor {
    id: "synthetic-local",
    aliases: &[],
    cli_sync: None,
    config_root: None,
    team: crate::providers::team_records::TeamSpec::NONE,
    login_store: None,
    login_dir_rule: login_dirs::LoginDirRule::NoFileTools,
    account_env: AccountEnvSpec {
        catalog_env_prefixes: &[],
        profile_dir: ProfileDirEnv::Custom(""),
        isolated_extra_env: &[],
        subscription_env_removals: &[],
        isolated_only_subscription_removals: &[],
        subscription_guard: SubscriptionGuard::Off,
        api_key: ApiKeyEnv {
            api_key_var: "",
            base_url_var: None,
            clear_vars_without_endpoint: &[],
            always_clear_vars: &[],
        },
    },
    ..<CodexAdapter as ProviderAdapter>::DESCRIPTOR
};
