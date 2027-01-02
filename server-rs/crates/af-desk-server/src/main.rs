#![forbid(unsafe_code)]

use std::io::Write;
use std::process::ExitCode;
use std::sync::Arc;

use af_desk_server::config::Config;
use af_desk_server::server::{ServerState, ShutdownSignals, bind_listener, serve_with_signals};
use serde::Serialize;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ReadyLine {
    ready: bool,
    url: String,
    ui_host: String,
    ui_url: String,
    port: u16,
}

#[cfg(feature = "test-support")]
fn read_test_bot_fixture_ports() -> Result<Vec<u16>, String> {
    match std::env::var_os(af_desk_server::server::TEST_BOT_FIXTURE_PORTS_ENV) {
        None => Ok(Vec::new()),
        Some(raw) => {
            let text = raw.into_string().map_err(|_| {
                format!(
                    "{} must be valid UTF-8",
                    af_desk_server::server::TEST_BOT_FIXTURE_PORTS_ENV
                )
            })?;
            af_desk_server::server::parse_test_bot_fixture_ports(&text)
        }
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    if let Some(status) = af_desk_server::mcp_schema_compat::stdio_proxy_entry().await {
        return status;
    }
    if let Some(status) = af_desk_server::qa_mcp::stdio_entry().await {
        return status;
    }
    if let Some(status) = af_desk_server::scrub_approval_secrets::cli_entry() {
        return status;
    }
    if let Some(status) = af_desk_server::mcp_env_exec::entry() {
        return status;
    }
    if let Some(status) = af_desk_server::attachment_mcp::stdio_entry() {
        return status;
    }
    af_desk_server::server::ensure_mcp_https_compat_forwarder();
    let config = match Config::from_args(std::env::args()) {
        Ok(cfg) => cfg,
        Err(err) => {
            eprintln!("af-desk-server: {err}");
            return ExitCode::from(2);
        }
    };

    #[cfg(feature = "test-support")]
    let test_bot_fixture_ports = match read_test_bot_fixture_ports() {
        Ok(ports) => ports,
        Err(err) => {
            eprintln!("af-desk-server: {err}");
            return ExitCode::from(2);
        }
    };

    let listener = match bind_listener(&config.host, config.port).await {
        Ok(listener) => listener,
        Err(err) => {
            eprintln!("af-desk-server: failed to bind listener: {err}");
            return ExitCode::from(1);
        }
    };

    let local_addr = match listener.local_addr() {
        Ok(addr) => addr,
        Err(err) => {
            eprintln!("af-desk-server: failed to inspect bound address: {err}");
            return ExitCode::from(1);
        }
    };

    let bound_port = local_addr.port();
    let display_host = if local_addr.ip().is_unspecified() {
        "127.0.0.1".to_string()
    } else if local_addr.ip().is_ipv6() {
        format!("[{}]", local_addr.ip())
    } else {
        local_addr.ip().to_string()
    };

    let state = match ServerState::from_config_for_addr(config, local_addr, None).await {
        Ok(state) => Arc::new(state),
        Err(err) => {
            eprintln!("af-desk-server: failed to initialize server: {err}");
            let unknown_migrations = matches!(
                err.downcast_ref::<af_desk_db::DbError>(),
                Some(af_desk_db::DbError::UnknownMigrations { .. })
            );
            return ExitCode::from(if unknown_migrations {
                af_protocol::host_mode::EXIT_UNKNOWN_MIGRATIONS
            } else {
                1
            });
        }
    };

    #[cfg(feature = "test-support")]
    for port in test_bot_fixture_ports {
        state.allow_test_bot_fixture_port(port);
    }

    if let Err(err) = ServerState::start_ingresses(&state).await {
        eprintln!("af-desk-server: failed to start ingresses: {err}");
        if let Some(attach) = &state.af_attach {
            attach.shutdown().await;
        }
        if let Some(projector) = &state.af_projector {
            projector.shutdown().await;
        }
        state.remote_relay_egress.shutdown().await;
        state.ssh_attach.shutdown().await;
        state.tailscale_serve.shutdown().await;
        state.release_lock();
        return ExitCode::from(1);
    }

    let signals = match ShutdownSignals::register() {
        Ok(signals) => signals,
        Err(err) => {
            eprintln!("af-desk-server: failed to register shutdown signals: {err}");
            if let Some(attach) = &state.af_attach {
                attach.shutdown().await;
            }
            if let Some(projector) = &state.af_projector {
                projector.shutdown().await;
            }
            state.remote_relay_egress.shutdown().await;
            state.ssh_attach.shutdown().await;
            state.tailscale_serve.shutdown().await;
            state.release_lock();
            return ExitCode::from(1);
        }
    };

    let ready = ReadyLine {
        ready: true,
        url: format!("http://{display_host}:{bound_port}"),
        ui_host: state.ui_host().to_string(),
        ui_url: state.ui_base_url(),
        port: bound_port,
    };
    if let Ok(line) = serde_json::to_string(&ready) {
        let mut stdout = std::io::stdout().lock();
        let _ = writeln!(stdout, "{line}");
        let _ = stdout.flush();
    }

    let serve_result = serve_with_signals(listener, Arc::clone(&state), signals).await;
    state.release_lock();
    drop(state);
    if let Err(err) = serve_result {
        eprintln!("af-desk-server: server error: {err}");
        return ExitCode::from(1);
    }

    ExitCode::SUCCESS
}
