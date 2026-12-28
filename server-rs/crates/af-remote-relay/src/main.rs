use std::collections::HashMap;
use std::env;
use std::net::SocketAddr;
use std::process::ExitCode;

use af_remote_relay::{
    ED25519_PUBLIC_KEY_BYTES, HostAuthMode, RelayConfig, RelayServer, SecretBytes,
};

fn parse_ed25519_keys(
    raw: &str,
) -> Result<HashMap<String, [u8; ED25519_PUBLIC_KEY_BYTES]>, String> {
    let decoded: HashMap<String, String> =
        serde_json::from_str(raw).map_err(|e| format!("invalid AF_RELAY_HOST_KEYS_JSON: {e}"))?;
    let mut keys = HashMap::with_capacity(decoded.len());
    for (host_id, hex_key) in decoded {
        let bytes = hex::decode(hex_key.trim())
            .map_err(|_| "invalid hex public key in AF_RELAY_HOST_KEYS_JSON".to_string())?;
        let key: [u8; ED25519_PUBLIC_KEY_BYTES] = bytes
            .try_into()
            .map_err(|_| "ed25519 public key must be 32 bytes".to_string())?;
        keys.insert(host_id, key);
    }
    Ok(keys)
}

fn load_config() -> Result<RelayConfig, String> {
    let bind_raw = env::var("AF_RELAY_BIND").unwrap_or_else(|_| "127.0.0.1:4430".to_string());
    let bind_addr: SocketAddr = bind_raw
        .parse()
        .map_err(|e| format!("invalid AF_RELAY_BIND: {e}"))?;

    let mode = env::var("AF_RELAY_HOST_AUTH_MODE").unwrap_or_else(|_| "ed25519".to_string());
    let host_auth = match mode.as_str() {
        "ed25519" => {
            let keys_raw = env::var("AF_RELAY_HOST_KEYS_JSON")
                .map_err(|_| "AF_RELAY_HOST_KEYS_JSON is required for ed25519 mode".to_string())?;
            let host_public_keys = parse_ed25519_keys(&keys_raw)?;
            HostAuthMode::Ed25519Allowlist { host_public_keys }
        }
        "hmac" => {
            let secret_hex = env::var("AF_RELAY_HMAC_SECRET_HEX")
                .map_err(|_| "AF_RELAY_HMAC_SECRET_HEX is required for hmac mode".to_string())?;
            let secret_bytes = hex::decode(secret_hex.trim())
                .map_err(|_| "AF_RELAY_HMAC_SECRET_HEX must be valid hex".to_string())?;
            let allowed_hosts = env::var("AF_RELAY_ALLOWED_HOSTS").ok().map(|raw| {
                raw.split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
                    .collect::<Vec<_>>()
            });
            HostAuthMode::HmacSharedSecret {
                secret: SecretBytes::new(secret_bytes),
                allowed_hosts,
            }
        }
        _ => return Err("AF_RELAY_HOST_AUTH_MODE must be ed25519 or hmac".to_string()),
    };

    let mut config = match host_auth {
        HostAuthMode::Ed25519Allowlist { host_public_keys } => {
            RelayConfig::with_ed25519_allowlist(bind_addr, host_public_keys)
        }
        HostAuthMode::HmacSharedSecret {
            secret,
            allowed_hosts,
        } => {
            let mut cfg = RelayConfig::with_hmac_secret(bind_addr, secret);
            cfg.host_auth = match cfg.host_auth {
                HostAuthMode::HmacSharedSecret { secret, .. } => HostAuthMode::HmacSharedSecret {
                    secret,
                    allowed_hosts,
                },
                other => other,
            };
            cfg
        }
    };

    if let Ok(ticket_hex) = env::var("AF_RELAY_CLIENT_TICKET_SECRET_HEX") {
        let bytes = hex::decode(ticket_hex.trim())
            .map_err(|_| "AF_RELAY_CLIENT_TICKET_SECRET_HEX must be valid hex".to_string())?;
        config.client_ticket_secret = Some(SecretBytes::new(bytes));
    }

    if let Ok(max_clients) = env::var("AF_RELAY_MAX_CLIENTS_PER_HOST") {
        config.max_clients_per_host = max_clients
            .parse()
            .map_err(|_| "invalid AF_RELAY_MAX_CLIENTS_PER_HOST".to_string())?;
    }

    config.validate().map_err(|e| e.to_string())?;
    Ok(config)
}

async fn wait_for_shutdown_signal() {
    #[cfg(unix)]
    {
        let mut sigterm = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("install SIGTERM handler");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = sigterm.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let config = match load_config() {
        Ok(cfg) => cfg,
        Err(err) => {
            eprintln!("af-remote-relay config error: {err}");
            return ExitCode::FAILURE;
        }
    };

    let server = match RelayServer::start(config).await {
        Ok(srv) => srv,
        Err(err) => {
            eprintln!("af-remote-relay failed to start: {err}");
            return ExitCode::FAILURE;
        }
    };

    eprintln!("af-remote-relay listening on {}", server.local_addr());
    wait_for_shutdown_signal().await;
    eprintln!("af-remote-relay draining");
    server.shutdown().await;
    eprintln!("af-remote-relay stopped");
    ExitCode::SUCCESS
}
