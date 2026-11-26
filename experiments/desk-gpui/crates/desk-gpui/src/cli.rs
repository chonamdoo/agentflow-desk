use anyhow::{Context, Result, bail};
use clap::{Parser, ValueEnum};
use std::path::PathBuf;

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
    pub fn resolve_explicit_token(&self) -> Result<Option<String>> {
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
}
