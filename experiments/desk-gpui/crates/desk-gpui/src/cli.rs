use anyhow::{Context, Result, bail};
use clap::{Parser, ValueEnum};
use std::path::PathBuf;

pub const DEFAULT_REMOTE_ATTACH_PORT: u16 = 4327;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum CliDiffScope {
    Session,
    Uncommitted,
}

#[derive(Debug, Clone, Parser)]
#[command(name = "desk-gpui", about = "AgentFlow Desk GPUI workbench")]
pub struct Args {
    #[arg(long)]
    pub url: Option<String>,

    #[arg(long, env = "DESK_TOKEN", hide_env_values = true)]
    pub token: Option<String>,

    #[arg(long)]
    pub token_file: Option<PathBuf>,

    #[arg(long)]
    pub home: Option<PathBuf>,

    #[arg(long, default_value_t = false)]
    pub no_autostart: bool,

    #[arg(long)]
    pub server_entry: Option<PathBuf>,

    #[arg(long)]
    pub node_bin: Option<PathBuf>,

    #[arg(long)]
    pub remote_ssh: Option<String>,

    #[arg(long)]
    pub remote_ssh_key: Option<PathBuf>,

    #[arg(long, default_value_t = DEFAULT_REMOTE_ATTACH_PORT)]
    pub remote_attach_port: u16,

    #[arg(long, hide = true, default_value = "ssh")]
    pub ssh_bin: PathBuf,

    #[arg(long)]
    pub session_id: Option<String>,

    #[arg(long)]
    pub pty_id: Option<String>,

    #[arg(long)]
    pub state_file: Option<PathBuf>,

    #[arg(long, value_enum, default_value = "session")]
    pub diff_scope: CliDiffScope,

    #[arg(long)]
    pub bench_report: Option<PathBuf>,

    #[arg(long)]
    pub pty_marker: Option<String>,

    #[arg(long)]
    pub auto_quit_after_ms: Option<u64>,
}

impl Args {
    pub fn is_remote_mode(&self) -> bool {
        self.remote_ssh
            .as_deref()
            .map(str::trim)
            .is_some_and(|s| !s.is_empty())
    }

    pub fn validate_mode(&self) -> Result<()> {
        if !self.is_remote_mode() {
            return Ok(());
        }
        if self.token.as_deref().is_some_and(|t| !t.trim().is_empty()) {
            bail!("--token cannot be combined with --remote-ssh (install tokens never leave the VM)");
        }
        if self.token_file.is_some() {
            bail!("--token-file cannot be combined with --remote-ssh");
        }
        if self.server_entry.is_some() {
            bail!("--server-entry cannot be combined with --remote-ssh");
        }
        if self.url.is_some() {
            bail!("--url cannot be combined with --remote-ssh");
        }
        if self.remote_attach_port == 0 {
            bail!("--remote-attach-port must be non-zero");
        }
        Ok(())
    }

    pub fn resolve_explicit_token(&self) -> Result<Option<String>> {
        if self.is_remote_mode() {
            self.validate_mode()?;
            return Ok(None);
        }
        if let Some(token) = &self.token {
            let trimmed = token.trim();
            if !trimmed.is_empty() {
                return Ok(Some(trimmed.to_string()));
            }
        }
        if let Some(path) = &self.token_file {
            let raw = std::fs::read_to_string(path)
                .with_context(|| format!("failed to read token file {}", path.display()))?;
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                bail!("token file {} is empty", path.display());
            }
            return Ok(Some(trimmed.to_string()));
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn hides_desk_token_env_value_in_help() {
        let cmd = Args::command();
        let token_arg = cmd
            .get_arguments()
            .find(|arg| arg.get_id() == "token")
            .expect("token arg");
        assert!(token_arg.is_hide_env_values_set());

        let mut test_cmd = Args::command();
        let help = test_cmd.render_help().to_string();
        assert!(help.contains("[env: DESK_TOKEN]"));
        assert!(!help.contains("DESK_TOKEN="));
    }

    #[test]
    fn parses_server_autostart_flags() {
        let defaults = Args::try_parse_from(["desk-gpui"]).expect("parse defaults");
        assert!(!defaults.no_autostart);
        assert!(defaults.server_entry.is_none());
        assert!(defaults.node_bin.is_none());
        assert!(!defaults.is_remote_mode());

        let parsed = Args::try_parse_from([
            "desk-gpui",
            "--no-autostart",
            "--server-entry",
            "/tmp/desk-server/cli.js",
            "--node-bin",
            "/opt/homebrew/bin/node",
        ])
        .expect("parse server flags");
        assert!(parsed.no_autostart);
        assert_eq!(
            parsed.server_entry,
            Some(PathBuf::from("/tmp/desk-server/cli.js"))
        );
        assert_eq!(
            parsed.node_bin,
            Some(PathBuf::from("/opt/homebrew/bin/node"))
        );
    }

    #[test]
    fn cli_remote_ssh_parses_and_rejects_incompatible_local_flags() {
        let remote = Args::try_parse_from([
            "desk-gpui",
            "--remote-ssh",
            "afdesk@10.6.4.21",
            "--remote-ssh-key",
            "/tmp/afdesk_fwd_key",
            "--remote-attach-port",
            "4327",
        ])
        .expect("parse remote flags");
        assert!(remote.is_remote_mode());
        assert!(remote.validate_mode().is_ok());

        for bad_argv in [
            vec!["desk-gpui", "--remote-ssh", "afdesk@vm", "--token", "local-tok"],
            vec![
                "desk-gpui",
                "--remote-ssh",
                "afdesk@vm",
                "--token-file",
                "/tmp/tok",
            ],
            vec![
                "desk-gpui",
                "--remote-ssh",
                "afdesk@vm",
                "--server-entry",
                "/tmp/cli.js",
            ],
            vec![
                "desk-gpui",
                "--remote-ssh",
                "afdesk@vm",
                "--url",
                "http://127.0.0.1:4317",
            ],
        ] {
            let parsed = Args::try_parse_from(bad_argv).expect("clap parse");
            assert!(parsed.validate_mode().is_err());
        }
    }
}
