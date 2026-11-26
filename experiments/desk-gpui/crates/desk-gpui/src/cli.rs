use anyhow::{Context, Result, bail};
use clap::{Parser, ValueEnum};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum CliDiffScope {
    Session,
    Uncommitted,
}

#[derive(Debug, Clone, Parser)]
#[command(name = "desk-gpui", about = "AgentFlow Desk GPUI thin client")]
pub struct Args {
    #[arg(long, default_value = "http://127.0.0.1:4317")]
    pub url: String,

    #[arg(long, env = "DESK_TOKEN")]
    pub token: Option<String>,

    #[arg(long)]
    pub token_file: Option<PathBuf>,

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
    pub fn resolve_token(&self) -> Result<String> {
        if let Some(token) = &self.token {
            let trimmed = token.trim();
            if !trimmed.is_empty() {
                return Ok(trimmed.to_string());
            }
        }
        if let Some(path) = &self.token_file {
            let raw = std::fs::read_to_string(path)
                .with_context(|| format!("failed to read token file {}", path.display()))?;
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                bail!("token file {} is empty", path.display());
            }
            return Ok(trimmed.to_string());
        }
        bail!("missing auth token: pass --token, --token-file, or DESK_TOKEN")
    }
}
