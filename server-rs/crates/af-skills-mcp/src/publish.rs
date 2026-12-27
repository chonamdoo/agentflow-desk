use std::net::SocketAddr;
use std::path::{self, PathBuf};

use af_skill_bundle::materialize::{ClientTarget, McpConfigFormat, builtin_client_targets};
use serde::Deserialize;
use serde_json::json;

use crate::wire::{MAX_TTL_MS, MIN_TTL_MS, ProtocolMode, SERVER_NAME, validate_mode_supported};

const EMBEDDED_PUBLISH_CONFIG: &str = include_str!("../publish.config.json");

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublishConfig {
    pub releases: Vec<String>,
}

/// Supported client configuration snippet targets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientConfigTarget {
    id: String,
    format: McpConfigFormat,
}

impl ClientConfigTarget {
    pub fn parse(raw: &str) -> Result<Self, String> {
        let target = ClientTarget::parse(raw).map_err(|err| err.to_string())?;
        Ok(Self {
            id: target.id().to_string(),
            format: target.mcp_config_format(),
        })
    }

    pub fn from_client_target(target: &ClientTarget) -> Self {
        Self {
            id: target.id().to_string(),
            format: target.mcp_config_format(),
        }
    }

    pub fn parse_with_format(raw: &str, format: McpConfigFormat) -> Result<Self, String> {
        let trimmed = raw.trim().to_ascii_lowercase();
        if trimmed.is_empty()
            || !trimmed
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
        {
            return Err(format!("Unsupported client config target '{raw}'"));
        }
        Ok(Self {
            id: trimmed,
            format,
        })
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn format(&self) -> McpConfigFormat {
        self.format
    }
}

/// Parsed CLI options for `desk-skills`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliOptions {
    pub only_id: Option<String>,
    pub mode: ProtocolMode,
    pub print_config: Option<ClientConfigTarget>,
    pub listen_local: Option<SocketAddr>,
    pub store: Option<PathBuf>,
    pub channel: Option<String>,
    pub ttl_ms: Option<u64>,
    pub receipt_log: Option<PathBuf>,
}

/// Parses and validates embedded `publish.config.json` release entries (`id@version`).
pub fn load_embedded_publish_config() -> Result<Vec<(String, String)>, String> {
    parse_publish_config_str(EMBEDDED_PUBLISH_CONFIG)
}

/// Parses a `publish.config.json` string into `(id, version)` pairs.
pub fn parse_publish_config_str(raw: &str) -> Result<Vec<(String, String)>, String> {
    let cfg: PublishConfig =
        serde_json::from_str(raw).map_err(|e| format!("Invalid publish.config.json: {e}"))?;
    let mut out = Vec::with_capacity(cfg.releases.len());
    for entry in cfg.releases {
        let Some((id, version)) = entry.split_once('@') else {
            return Err(format!("Invalid publish release spec '{entry}'"));
        };
        if id.trim().is_empty() || version.trim().is_empty() {
            return Err(format!("Invalid publish release spec '{entry}'"));
        }
        out.push((id.trim().to_string(), version.trim().to_string()));
    }
    Ok(out)
}

/// Parses CLI arguments for `desk-skills`.
pub fn parse_cli_args(args: &[String]) -> Result<CliOptions, String> {
    let mut only_id: Option<String> = None;
    let mut explicit_mode: Option<ProtocolMode> = None;
    let mut no_beta = false;
    let mut print_config_raw: Option<String> = None;
    let mut config_format: Option<McpConfigFormat> = None;
    let mut listen_local: Option<SocketAddr> = None;
    let mut store: Option<PathBuf> = None;
    let mut channel: Option<String> = None;
    let mut ttl_ms: Option<u64> = None;
    let mut receipt_log: Option<PathBuf> = None;

    let mut i = 0usize;
    while i < args.len() {
        let flag = args[i].as_str();
        match flag {
            "--only" => {
                if only_id.is_some() {
                    return Err("Duplicate '--only' flag".to_string());
                }
                let val = next_flag_value(args, &mut i, "--only")?;
                only_id = Some(val);
            }
            "--no-beta" => {
                if explicit_mode.is_some() {
                    return Err("Cannot combine '--no-beta' with '--mode'".to_string());
                }
                if no_beta {
                    return Err("Duplicate '--no-beta' flag".to_string());
                }
                no_beta = true;
            }
            "--mode" => {
                if no_beta {
                    return Err("Cannot combine '--mode' with '--no-beta'".to_string());
                }
                if explicit_mode.is_some() {
                    return Err("Duplicate '--mode' flag".to_string());
                }
                let val = next_flag_value(args, &mut i, "--mode")?;
                let parsed = match val.as_str() {
                    "unified" => ProtocolMode::Unified,
                    "standard" => ProtocolMode::StandardOnly,
                    "sep2640-only" => ProtocolMode::Sep2640Only,
                    other => {
                        return Err(format!(
                            "Unsupported mode '{other}': expected unified, standard, or sep2640-only"
                        ));
                    }
                };
                validate_mode_supported(parsed)?;
                explicit_mode = Some(parsed);
            }
            "--print-config" => {
                if print_config_raw.is_some() {
                    return Err("Duplicate '--print-config' flag".to_string());
                }
                print_config_raw = Some(next_flag_value(args, &mut i, "--print-config")?);
            }
            "--config-format" => {
                if config_format.is_some() {
                    return Err("Duplicate '--config-format' flag".to_string());
                }
                let val = next_flag_value(args, &mut i, "--config-format")?;
                config_format = Some(McpConfigFormat::parse(&val).map_err(|err| err.to_string())?);
            }
            "--listen-local" => {
                if listen_local.is_some() {
                    return Err("Duplicate '--listen-local' flag".to_string());
                }
                let val = next_flag_value(args, &mut i, "--listen-local")?;
                listen_local = Some(parse_listen_local(&val)?);
            }
            "--store" => {
                if store.is_some() {
                    return Err("Duplicate '--store' flag".to_string());
                }
                let val = next_flag_value(args, &mut i, "--store")?;
                store = Some(
                    path::absolute(&val).map_err(|e| format!("Invalid --store '{val}': {e}"))?,
                );
            }
            "--channel" => {
                if channel.is_some() {
                    return Err("Duplicate '--channel' flag".to_string());
                }
                channel = Some(next_flag_value(args, &mut i, "--channel")?);
            }
            "--ttl-ms" => {
                if ttl_ms.is_some() {
                    return Err("Duplicate '--ttl-ms' flag".to_string());
                }
                let val = next_flag_value(args, &mut i, "--ttl-ms")?;
                ttl_ms = Some(val.parse::<u64>().map_err(|_| {
                    format!("--ttl-ms must be a non-negative integer, got '{val}'")
                })?);
            }
            "--receipt-log" => {
                if receipt_log.is_some() {
                    return Err("Duplicate '--receipt-log' flag".to_string());
                }
                let val = next_flag_value(args, &mut i, "--receipt-log")?;
                receipt_log = Some(
                    path::absolute(&val)
                        .map_err(|e| format!("Invalid --receipt-log '{val}': {e}"))?,
                );
            }
            other => {
                let clients = builtin_client_targets()
                    .iter()
                    .map(|spec| spec.id.as_str())
                    .collect::<Vec<_>>()
                    .join("|");
                return Err(format!(
                    "Unsupported argument '{other}': allowed flags are --only <id>, --no-beta, --mode <unified|standard|sep2640-only>, --print-config <{clients}|custom> [--config-format <json-stdio|json|toml>], --listen-local <loopback-ip:port>, --store <dir> --channel <name>, --ttl-ms <{MIN_TTL_MS}..{MAX_TTL_MS}>, --receipt-log <path>"
                ));
            }
        }
        i += 1;
    }

    let mode = if no_beta {
        ProtocolMode::StandardOnly
    } else if let Some(m) = explicit_mode {
        m
    } else {
        ProtocolMode::compile_default()
    };

    let print_config = match (print_config_raw, config_format) {
        (Some(raw), Some(format)) => Some(ClientConfigTarget::parse_with_format(&raw, format)?),
        (Some(raw), None) => Some(ClientConfigTarget::parse(&raw).map_err(|_| {
            let clients = builtin_client_targets()
                .iter()
                .map(|spec| spec.id.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                "Unsupported client config target '{raw}': expected one of [{clients}] or pass --config-format <json-stdio|json|toml>"
            )
        })?),
        (None, Some(_)) => {
            return Err("'--config-format' requires '--print-config'".to_string());
        }
        (None, None) => None,
    };

    if store.is_some() != channel.is_some() {
        return Err("'--store' and '--channel' must be given together".to_string());
    }

    if listen_local.is_some() {
        if print_config.is_some() {
            return Err("Cannot combine '--listen-local' with '--print-config'".to_string());
        }
        if mode == ProtocolMode::StandardOnly {
            return Err(
                "'--listen-local' serves protocol 2026-07-28 and cannot run in standard-only mode"
                    .to_string(),
            );
        }
    }

    Ok(CliOptions {
        only_id,
        mode,
        print_config,
        listen_local,
        store,
        channel,
        ttl_ms,
        receipt_log,
    })
}

/// Renders ready-to-use MCP client registration config for Claude Code, Codex CLI, or agy CLI.
pub fn render_client_config(
    target: &ClientConfigTarget,
    bin_path: &str,
    opts: &CliOptions,
) -> String {
    let mut cli_args: Vec<String> = Vec::new();
    match opts.mode {
        ProtocolMode::Unified => {}
        ProtocolMode::StandardOnly => {
            if cfg!(feature = "sep2640-beta") {
                cli_args.push("--no-beta".to_string());
            }
        }
        ProtocolMode::Sep2640Only => {
            cli_args.push("--mode".to_string());
            cli_args.push("sep2640-only".to_string());
        }
    }
    if let Some(ref only) = opts.only_id {
        cli_args.push("--only".to_string());
        cli_args.push(only.clone());
    }
    if let (Some(store), Some(channel)) = (&opts.store, &opts.channel) {
        cli_args.push("--store".to_string());
        cli_args.push(store.to_string_lossy().into_owned());
        cli_args.push("--channel".to_string());
        cli_args.push(channel.clone());
    }
    if let Some(ttl_ms) = opts.ttl_ms {
        cli_args.push("--ttl-ms".to_string());
        cli_args.push(ttl_ms.to_string());
    }
    if let Some(ref receipt_log) = opts.receipt_log {
        cli_args.push("--receipt-log".to_string());
        cli_args.push(receipt_log.to_string_lossy().into_owned());
    }

    match target.format() {
        McpConfigFormat::JsonMcpServersStdio => {
            let payload = json!({
                "mcpServers": {
                    (SERVER_NAME): {
                        "type": "stdio",
                        "command": bin_path,
                        "args": cli_args
                    }
                }
            });
            serde_json::to_string_pretty(&payload).expect("serialize stdio json config")
        }
        McpConfigFormat::JsonMcpServers => {
            let payload = json!({
                "mcpServers": {
                    (SERVER_NAME): {
                        "command": bin_path,
                        "args": cli_args
                    }
                }
            });
            serde_json::to_string_pretty(&payload).expect("serialize json config")
        }
        McpConfigFormat::TomlMcpServers => {
            let cmd_escaped = serde_json::to_string(bin_path).expect("escape bin_path");
            let args_escaped = serde_json::to_string(&cli_args).expect("escape cli_args");
            format!("[mcp_servers.{SERVER_NAME}]\ncommand = {cmd_escaped}\nargs = {args_escaped}")
        }
    }
}

#[cfg(feature = "sep2640-beta")]
fn parse_listen_local(raw: &str) -> Result<SocketAddr, String> {
    crate::http::parse_loopback_addr(raw)
}

#[cfg(not(feature = "sep2640-beta"))]
fn parse_listen_local(_raw: &str) -> Result<SocketAddr, String> {
    Err("'--listen-local' requires feature 'sep2640-beta'".to_string())
}

fn next_flag_value(args: &[String], index: &mut usize, flag: &str) -> Result<String, String> {
    let Some(val) = args.get(*index + 1) else {
        return Err(format!("Flag '{flag}' requires a value"));
    };
    let trimmed = val.trim();
    if trimmed.is_empty() || trimmed.starts_with('-') {
        return Err(format!("Flag '{flag}' requires a non-flag value"));
    }
    *index += 1;
    Ok(trimmed.to_string())
}
