pub(crate) const PATTERNS_SELF_PATH: &str =
    "server-rs/crates/af-arch-lint/src/agy_terms/patterns.rs";
pub(crate) const AGY_ACCOUNT_PATH: &str = "server-rs/crates/af-desk-server/src/agy_account.rs";
pub(crate) const PROVIDERS_AGY_PATH: &str = "server-rs/crates/af-desk-server/src/providers/agy.rs";
pub(crate) const PROVIDERS_GROK_PATH: &str =
    "server-rs/crates/af-desk-server/src/providers/grok.rs";
pub(crate) const AGY_ACP_PATH: &str = "server-rs/crates/af-desk-server/src/agy_acp.rs";
pub(crate) const AGY_USAGE_PROBE_PATH: &str =
    "server-rs/crates/af-desk-server/src/providers/agy_usage_probe.rs";
pub(crate) const AGY_MODEL_DISCOVERY_PATH: &str =
    "server-rs/crates/af-desk-server/src/providers/agy_model_discovery.rs";
pub(crate) const PROVIDERS_CLAUDE_PATH: &str =
    "server-rs/crates/af-desk-server/src/providers/claude.rs";
pub(crate) const JOURNEY_FAKE_CLI_PATH: &str = "server-rs/crates/af-journey-runner/src/fake_cli.rs";
pub(crate) const AF_CLI_PATH: &str = "server-rs/crates/af-desk-server/src/features/af_cli/cli.rs";
pub(crate) const ATTACH_PLAN_PATH: &str =
    "server-rs/crates/af-desk-server/src/features/af_cli/attach_plan.rs";
pub(crate) const VAULT_CARGO_TOML_PATH: &str = "server-rs/crates/af-vault/Cargo.toml";
pub(crate) const VAULT_OS_KEYSTORE_PATH: &str = "server-rs/crates/af-vault/src/os_keystore.rs";
pub(crate) const SMALLS_PATH: &str = "server-rs/crates/af-desk-server/src/routes_batch2/smalls.rs";
pub(crate) const MOBILE_PARITY_PATH: &str =
    "server-rs/crates/af-desk-server/src/routes_batch3/mobile_parity.rs";
pub(crate) const PERSONAL_CALENDAR_PATH: &str =
    "server-rs/crates/af-desk-server/src/personal_connections/calendar.rs";
pub(crate) const CALENDAR_SCOPE: &str = "https://www.googleapis.com/auth/calendar.freebusy";
pub(crate) const CALENDAR_WRITE_SCOPE: &str = "https://www.googleapis.com/auth/calendar.events";
pub(crate) const CALENDAR_FREEBUSY: &str = "https://www.googleapis.com/calendar/v3/freeBusy";
pub(crate) const CALENDAR_API_BASE: &str = "https://www.googleapis.com";
pub(crate) const PERSONAL_OAUTH_PATH: &str =
    "server-rs/crates/af-desk-server/src/routes_batch3/personal_oauth.rs";
pub(crate) const PERSONAL_USERINFO_URL: &str = "https://openidconnect.googleapis.com/v1/userinfo";
pub(crate) const PERSONAL_REVOKE_URL: &str = "https://oauth2.googleapis.com/revoke";
pub(crate) const CONNECTORS_RUNTIME_PATH: &str =
    "server-rs/crates/af-desk-server/src/routes_batch3/connectors_runtime.rs";
pub(crate) const DIRECT_API_BINDING_PATH: &str =
    "server-rs/crates/af-desk-db-core/src/settings_rules.rs";

pub(crate) const GOOGLEAPIS_HOST: &str = "googleapis.com";
pub(crate) const GEMINI_IMAGE_BASE_URL: &str = "https://generativelanguage.googleapis.com";
pub(crate) const GOOGLE_DIRECT_API_HOST: &str = "generativelanguage.googleapis.com";
pub(crate) const FCM_SEND_BASE_URL: &str = "https://fcm.googleapis.com";
pub(crate) const FCM_OAUTH_SCOPE: &str = "https://www.googleapis.com/auth/firebase.messaging";
pub(crate) const GMAIL_API_BASE_URL: &str = "https://gmail.googleapis.com";
pub(crate) const GMAIL_OAUTH_SCOPE_PREFIX: &str = "https://www.googleapis.com/auth/gmail.";
pub(crate) const GOOGLE_OAUTH_TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
pub(crate) const ANTIGRAVITY_HOST: &str = "antigravity.google";
pub(crate) const INSTALL_HINT_CMD: &str = "curl -fssl https://antigravity.google/install.sh | sh";
pub(crate) const INSTALL_HINT_DOCS: &str = "https://antigravity.google/docs/getting-started";
pub(crate) const DANGER_SKIP_FLAG: &str = "--dangerously-skip-permissions";

pub(crate) const ALWAYS_FORBIDDEN_FLAGS: &str = "--override_user_agent_name -override_user_agent_name --cloud_code_endpoint -cloud_code_endpoint --use_stubby_auth -use_stubby_auth --json-schema -json-schema --worker --remote-agent --remote-control";
pub(crate) const KEYCHAIN_CRATES: &str =
    "security-framework security-framework-sys keyring secret-service oo7 libsecret";
pub(crate) const KEYCHAIN_API_IDENTS: &str = "security_framework SecItemCopyMatching SecKeychainFindGenericPassword SecKeychainFindInternetPassword SecKeychainItemCopyContent SecKeychainCopyDefault SecKeychainSearchCreateFromAttributes CredReadW CredReadA CredEnumerateW CredEnumerateA";
pub(crate) const KEYCHAIN_SUBCMDS: &str =
    "find-generic-password find-internet-password dump-keychain";
pub(crate) const ALLOWLISTED_SUBCMDS: &str = "acp usage models conversations --version";
pub(crate) const DISALLOWED_SUBCMDS: &str = "-p --print chat exec run agent serve login auth -c --continue --conversation --prompt --bare --safe-mode --mode";
pub(crate) const WRAPPER_BINS: &str = "sh bash zsh dash fish env sudo nohup timeout xargs nice ionice sandbox-exec cmd powershell pwsh tmux screen script osascript ssh launchctl open";
pub(crate) const DIRECT_CHILD_FS_BINS: &str = "cp cat tar rsync ditto mv ln dd head tail";
pub(crate) const SHELL_FS_CMDS: &str = "cp cat tar rsync ditto mv ln";
pub(crate) const TEMPDIR_IDENTS: &str = "temp_dir tempdir temp_root TempDir tempfile";
pub(crate) const AGY_IDENT_SOURCES: &str =
    "resolve_agy_account_env resolve_isolated_profile_path legacy_candidates";
pub(crate) const FS_READ_NAMES: &str =
    "read read_to_string read_dir read_link copy rename hard_link soft_link symlink canonicalize";
pub(crate) const FS_WRITE_NAMES: &str = "write remove_file remove_dir remove_dir_all";
pub(crate) const FS_PROBE_NAMES: &str = "exists try_exists metadata symlink_metadata";

pub(crate) const MSG_FS_READ: &str =
    "file read/copy/rename/open in function touching agy credential or home path is forbidden (T1)";
pub(crate) const MSG_FS_CHILD: &str = "child process filesystem command in function touching agy credential or home path is forbidden (T1)";
pub(crate) const MSG_FS_WRITE: &str =
    "file write/remove in function touching agy credential or home path is forbidden (T1)";
pub(crate) const MSG_FS_TEST_WRITE: &str =
    "file write/remove on agy path in test without tempdir isolation is forbidden (T1)";
pub(crate) const MSG_FS_PROBE: &str = "filesystem probe on agy credential or home path is only allowlisted in agy_account::is_agy_dir_initialized (T1)";
pub(crate) const MSG_FS_DIR: &str =
    "directory probe on agy credential or home path is only allowlisted in agy_account.rs (T1)";
pub(crate) const MSG_KC_API: &str = "keychain query API or CLI subcommand is forbidden (T1)";
pub(crate) const MSG_KC_CLI: &str =
    "invoking OS keychain CLI (security/secret-tool) is forbidden (T1)";
pub(crate) const MSG_KC_FN: &str = "invoking OS keychain CLI in function referencing security/secret-tool binary is forbidden (T1)";
pub(crate) const MSG_LAUNCH: &str =
    "launching agy binary outside allowlisted modules is forbidden (T2)";
pub(crate) const MSG_LAUNCH_STR: &str =
    "launching agy binary via command string outside allowlisted modules is forbidden (T2)";
pub(crate) const MSG_LAUNCH_WRAP: &str =
    "launching agy binary via command wrapper outside allowlisted modules is forbidden (T2)";
pub(crate) const MSG_ACP_SESSION: &str = "constructing TurnTransport::AcpSession outside providers/agy.rs and providers/grok.rs is forbidden (T2)";
pub(crate) const MSG_SUBCMD: &str = "agy invocation must use allowlisted subcommand (acp, usage, models, conversations, --version) (T2)";
pub(crate) const MSG_SUBCMD_VAR: &str =
    "disallowed agy subcommand variable passed to argv construction (T2)";
pub(crate) const MSG_SUBCMD_ARGV: &str =
    "disallowed agy subcommand or -p/print/mode flag in argv construction (T2)";
pub(crate) const MSG_SUBCMD_CONST: &str =
    "disallowed agy subcommand or non-ACP mode flag in const argv array (T2)";
pub(crate) const MSG_ACP_ARGS: &str =
    "AGY_ACP_ARGS must start with allowlisted 'acp' subcommand (T2)";
pub(crate) const MSG_CONST_SUBCMD: &str = "agy const argv array must start with allowlisted subcommand (acp, usage, models, conversations, --version) (T2)";
pub(crate) const MSG_GOOGLEAPI: &str = "direct Google API endpoint call is forbidden (T2)";
pub(crate) const MSG_ANTIGRAVITY: &str =
    "direct antigravity.google endpoint reference outside install hint is forbidden (T2)";
pub(crate) const MSG_FLAG: &str = "forbidden agy flag is disallowed in source (T2/T6)";
pub(crate) const MSG_DANGER: &str =
    "forbidden --dangerously-skip-permissions flag outside Claude-only path (T2)";
