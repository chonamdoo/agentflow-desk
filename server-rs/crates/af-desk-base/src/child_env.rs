use af_vault::AFDESK_VAULT_KEY_ENV;

/// Strips `AFDESK_VAULT_KEY` from a `tokio::process::Command` child environment.
pub fn scrub_child_command_env(cmd: &mut tokio::process::Command) {
    cmd.env_remove(AFDESK_VAULT_KEY_ENV);
}
