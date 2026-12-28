use std::collections::HashMap;
use std::env;
use std::net::SocketAddr;
use std::process::ExitCode;

use af_remote_relay::{ED25519_PUBLIC_KEY_BYTES, RelayConfig, RelayServer, SecretBytes};
use zeroize::{Zeroize, Zeroizing};

fn parse_ed25519_keys(
    raw: &str,
) -> Result<HashMap<String, [u8; ED25519_PUBLIC_KEY_BYTES]>, String> {
    let decoded: HashMap<String, String> =
        serde_json::from_str(raw).map_err(|_| "invalid AF_RELAY_HOST_KEYS_JSON".to_string())?;
    let mut keys = HashMap::with_capacity(decoded.len());
    for (host_id, mut hex_key) in decoded {
        let bytes_res = hex::decode(hex_key.trim());
        hex_key.zeroize();
        let bytes = bytes_res
            .map_err(|_| "invalid hex public key in AF_RELAY_HOST_KEYS_JSON".to_string())?;
        let key: [u8; ED25519_PUBLIC_KEY_BYTES] = bytes
            .try_into()
            .map_err(|_| "ed25519 public key must be 32 bytes".to_string())?;
        keys.insert(host_id, key);
    }
    Ok(keys)
}

fn parse_hmac_host_keys(raw: &str) -> Result<HashMap<String, SecretBytes>, String> {
    let mut decoded: HashMap<String, String> = serde_json::from_str(raw)
        .map_err(|_| "invalid AF_RELAY_HOST_HMAC_KEYS_JSON".to_string())?;
    let mut keys = HashMap::with_capacity(decoded.len());
    let mut parse_err = None;
    for (host_id, mut hex_secret) in decoded.drain() {
        if parse_err.is_some() {
            hex_secret.zeroize();
            continue;
        }
        let bytes_res = hex::decode(hex_secret.trim());
        hex_secret.zeroize();
        match bytes_res {
            Ok(bytes) => {
                keys.insert(host_id, SecretBytes::new(bytes));
            }
            Err(_) => {
                parse_err = Some("invalid hex secret in AF_RELAY_HOST_HMAC_KEYS_JSON".to_string());
            }
        }
    }
    if let Some(err) = parse_err {
        return Err(err);
    }
    Ok(keys)
}

fn load_config_from<F>(get_var: F) -> Result<RelayConfig, String>
where
    F: Fn(&str) -> Result<String, env::VarError>,
{
    let bind_raw = get_var("AF_RELAY_BIND").unwrap_or_else(|_| "127.0.0.1:4430".to_string());
    let bind_addr: SocketAddr = bind_raw
        .parse()
        .map_err(|_| "invalid AF_RELAY_BIND".to_string())?;

    let mode = get_var("AF_RELAY_HOST_AUTH_MODE").unwrap_or_else(|_| "ed25519".to_string());
    let mut config = match mode.as_str() {
        "ed25519" => {
            let keys_raw =
                Zeroizing::new(get_var("AF_RELAY_HOST_KEYS_JSON").map_err(|_| {
                    "AF_RELAY_HOST_KEYS_JSON is required for ed25519 mode".to_string()
                })?);
            let host_public_keys = parse_ed25519_keys(&keys_raw)?;
            RelayConfig::with_ed25519_allowlist(bind_addr, host_public_keys)
        }
        "hmac" => {
            let keys_raw =
                Zeroizing::new(get_var("AF_RELAY_HOST_HMAC_KEYS_JSON").map_err(|_| {
                    "AF_RELAY_HOST_HMAC_KEYS_JSON is required for hmac mode".to_string()
                })?);
            let host_secrets = parse_hmac_host_keys(&keys_raw)?;
            RelayConfig::with_hmac_allowlist(bind_addr, host_secrets)
        }
        _ => return Err("AF_RELAY_HOST_AUTH_MODE must be ed25519 or hmac".to_string()),
    };

    let ticket_hex = Zeroizing::new(
        get_var("AF_RELAY_CLIENT_TICKET_SECRET_HEX")
            .map_err(|_| "AF_RELAY_CLIENT_TICKET_SECRET_HEX is required".to_string())?,
    );
    let bytes = hex::decode(ticket_hex.trim())
        .map_err(|_| "AF_RELAY_CLIENT_TICKET_SECRET_HEX must be valid hex".to_string())?;
    config.client_ticket_secret = Some(SecretBytes::new(bytes));

    if let Ok(max_clients) = get_var("AF_RELAY_MAX_CLIENTS_PER_HOST") {
        config.max_clients_per_host = max_clients
            .parse()
            .map_err(|_| "invalid AF_RELAY_MAX_CLIENTS_PER_HOST".to_string())?;
    }

    config.validate().map_err(|e| e.to_string())?;
    Ok(config)
}

fn load_config() -> Result<RelayConfig, String> {
    load_config_from(|name| env::var(name))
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

    eprintln!("af-remote-relay started");
    wait_for_shutdown_signal().await;
    eprintln!("af-remote-relay draining");
    server.shutdown().await;
    eprintln!("af-remote-relay stopped");
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_config_always_requires_client_ticket_secret() {
        let host_key_hex = hex::encode([0x11u8; ED25519_PUBLIC_KEY_BYTES]);
        let host_keys_json = format!(r#"{{"host-a":"{host_key_hex}"}}"#);
        let err = load_config_from(|name| match name {
            "AF_RELAY_HOST_AUTH_MODE" => Ok("ed25519".to_string()),
            "AF_RELAY_HOST_KEYS_JSON" => Ok(host_keys_json.clone()),
            "AF_RELAY_ALLOW_UNAUTHENTICATED_CLIENTS_DEV" => Ok("1".to_string()),
            _ => Err(env::VarError::NotPresent),
        })
        .unwrap_err();
        assert_eq!(err, "AF_RELAY_CLIENT_TICKET_SECRET_HEX is required");

        let ticket_hex = hex::encode([0x22u8; 32]);
        let cfg = load_config_from(|name| match name {
            "AF_RELAY_HOST_AUTH_MODE" => Ok("ed25519".to_string()),
            "AF_RELAY_HOST_KEYS_JSON" => Ok(host_keys_json.clone()),
            "AF_RELAY_CLIENT_TICKET_SECRET_HEX" => Ok(ticket_hex.clone()),
            _ => Err(env::VarError::NotPresent),
        })
        .unwrap();
        assert!(cfg.client_ticket_secret.is_some());
    }
}
