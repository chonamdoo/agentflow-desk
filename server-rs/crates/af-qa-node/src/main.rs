#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use af_qa_node::client::ClientError;
use af_qa_node::config::{default_config_path, load_config, sanitize_secret_text};
use af_qa_node::executor::AppQaCliExecutor;
use af_qa_node::hybrid_runtime::{
    HybridExecInput, HybridNodeRuntime, HybridTrustStore, enroll_trust_store_locked,
    inspect_hybrid_state_dir, load_trust_store, revoke_trust_store_auth_session_locked,
    rotate_trust_store_auth_session_locked,
};
use af_qa_node::probe::SystemDeviceProbe;
use af_qa_node::remote_channel::{HttpEncryptedRemoteChannel, load_remote_identity_file};
use af_qa_node::remote_transport::{
    EncryptedRemoteTransport, EncryptedRemoteTransportConfig, verify_hybrid_trust_store_for_qa_node,
};
use af_qa_node::runner::{
    DEFAULT_HEARTBEAT_MS, DEFAULT_LEASE_TTL_MS, DEFAULT_POLL_MS, PairParams, QaNodeRunner,
    RunOptions, RunnerError, run_once_exit_code, run_pair, run_status,
};
use af_qa_node::transport::{ENCRYPTED_REMOTE_TRANSPORT_DISABLED_CODE, is_class_b_disabled};

const USAGE: &str = "\
Usage:
  qa-node pair --url <desk-url> --code <pair-code> --node-id <id> [--config <path>] [--device-name <name>] [--project-id <id>]... [--platform <android|ios>]... [--json]
  qa-node status [--config <path>] [--json]
  qa-node run [--config <path>] [--once] [--poll-ms <ms>] [--heartbeat-ms <ms>] [--lease-ttl-ms <ms>] [--app-qa-bin <path>] [--journal-dir <path>] [--encrypted-remote --hybrid-state-dir <path> --coordinator-host-id <id> --remote-endpoint <url> --remote-identity-file <path>] [--json]
  qa-node hybrid-status [--state-dir <path>] [--json]
  qa-node hybrid-enroll --state-dir <path> --trust-store <path> [--json]
  qa-node hybrid-session --state-dir <path> (--rotate <session-id> | --revoke) [--node-id <id>] [--json]
  qa-node hybrid-exec --state-dir <path> --request <path> [--json]
";

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = dispatch(&args).await;
    ExitCode::from(code)
}

async fn dispatch(args: &[String]) -> u8 {
    let Some(subcmd) = args.first().map(String::as_str) else {
        eprint!("{USAGE}");
        return 2;
    };
    match subcmd {
        "-h" | "--help" | "help" => {
            print!("{USAGE}");
            0
        }
        "pair" => cmd_pair(&args[1..]).await,
        "status" => cmd_status(&args[1..]).await,
        "run" => cmd_run(&args[1..]).await,
        "hybrid-status" => cmd_hybrid_status(&args[1..]),
        "hybrid-enroll" => cmd_hybrid_enroll(&args[1..]),
        "hybrid-session" => cmd_hybrid_session(&args[1..]),
        "hybrid-exec" => cmd_hybrid_exec(&args[1..]),
        other => {
            eprintln!("unknown subcommand: {other}\n{USAGE}");
            2
        }
    }
}

async fn cmd_pair(args: &[String]) -> u8 {
    let mut url: Option<String> = None;
    let mut code: Option<String> = None;
    let mut node_id: Option<String> = None;
    let mut config_path: Option<PathBuf> = None;
    let mut device_name = String::from("Mac QA Node");
    let mut platforms = Vec::new();
    let mut project_ids = Vec::new();
    let mut json_out = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--url" => {
                let Some(v) = args.get(i + 1) else {
                    eprintln!("missing value for --url");
                    return 2;
                };
                url = Some(v.clone());
                i += 2;
            }
            "--code" => {
                let Some(v) = args.get(i + 1) else {
                    eprintln!("missing value for --code");
                    return 2;
                };
                code = Some(v.clone());
                i += 2;
            }
            "--node-id" => {
                let Some(v) = args.get(i + 1) else {
                    eprintln!("missing value for --node-id");
                    return 2;
                };
                node_id = Some(v.clone());
                i += 2;
            }
            "--config" => {
                let Some(v) = args.get(i + 1) else {
                    eprintln!("missing value for --config");
                    return 2;
                };
                config_path = Some(PathBuf::from(v));
                i += 2;
            }
            "--device-name" => {
                let Some(v) = args.get(i + 1) else {
                    eprintln!("missing value for --device-name");
                    return 2;
                };
                device_name = v.clone();
                i += 2;
            }
            "--platform" => {
                let Some(v) = args.get(i + 1) else {
                    eprintln!("missing value for --platform");
                    return 2;
                };
                platforms.push(v.clone());
                i += 2;
            }
            "--project-id" => {
                let Some(v) = args.get(i + 1) else {
                    eprintln!("missing value for --project-id");
                    return 2;
                };
                project_ids.push(v.clone());
                i += 2;
            }
            "--json" => {
                json_out = true;
                i += 1;
            }
            "-h" | "--help" => {
                print!("{USAGE}");
                return 0;
            }
            unknown => {
                eprintln!("unknown flag for pair: {unknown}");
                return 2;
            }
        }
    }

    let (Some(url), Some(code), Some(node_id)) = (url, code, node_id) else {
        eprintln!("pair requires --url, --code, and --node-id\n{USAGE}");
        return 2;
    };

    let secret_code = code.clone();
    let params = PairParams {
        url,
        code,
        node_id,
        device_name,
        config_path: config_path.unwrap_or_else(default_config_path),
        platforms,
        project_ids,
    };

    match run_pair(params).await {
        Ok(outcome) => {
            if json_out {
                if let Ok(line) = serde_json::to_string_pretty(&outcome) {
                    println!("{line}");
                }
            } else {
                println!(
                    "paired qa-node '{}' (session: {}) -> {}",
                    outcome.config.node_id, outcome.config.session_id, outcome.config_path
                );
            }
            0
        }
        Err(err) => {
            let safe = sanitize_secret_text(&err.to_string(), &[secret_code.as_str()]);
            eprintln!("pair failed: {safe}");
            runner_error_exit_code(&err)
        }
    }
}

async fn cmd_status(args: &[String]) -> u8 {
    let mut config_path: Option<PathBuf> = None;
    let mut json_out = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--config" => {
                let Some(v) = args.get(i + 1) else {
                    eprintln!("missing value for --config");
                    return 2;
                };
                config_path = Some(PathBuf::from(v));
                i += 2;
            }
            "--json" => {
                json_out = true;
                i += 1;
            }
            "-h" | "--help" => {
                print!("{USAGE}");
                return 0;
            }
            unknown => {
                eprintln!("unknown flag for status: {unknown}");
                return 2;
            }
        }
    }

    let path = config_path.unwrap_or_else(default_config_path);
    let probe = SystemDeviceProbe::default();
    match run_status(&path, &probe).await {
        Ok(report) => {
            if json_out {
                if let Ok(line) = serde_json::to_string_pretty(&report) {
                    println!("{line}");
                }
            } else {
                println!(
                    "config: {} (configured={})",
                    report.config_path, report.configured
                );
                if let Some(ref cfg) = report.config {
                    println!(
                        "node: {} url={} session={} token_configured={}",
                        cfg.node_id, cfg.url, cfg.session_id, cfg.token_configured
                    );
                }
                println!(
                    "devices: android={} ios={}",
                    report.devices.android.len(),
                    report.devices.ios.len()
                );
                println!(
                    "hygiene: clean={} findings={}",
                    report.hygiene.clean,
                    report.hygiene.findings.len()
                );
                if let Some(ref health) = report.desk_health {
                    println!("desk_health: reachable={}", health.reachable);
                }
            }
            0
        }
        Err(err) => {
            eprintln!(
                "status failed: {}",
                af_redact::redact_sensitive_text(&err.to_string())
            );
            runner_error_exit_code(&err)
        }
    }
}

async fn cmd_run(args: &[String]) -> u8 {
    let mut config_path: Option<PathBuf> = None;
    let mut once = false;
    let mut poll_ms = DEFAULT_POLL_MS;
    let mut heartbeat_ms = DEFAULT_HEARTBEAT_MS;
    let mut lease_ttl_ms = DEFAULT_LEASE_TTL_MS;
    let mut app_qa_bin = PathBuf::from("app-qa");
    let mut journal_dir: Option<PathBuf> = None;
    let mut encrypted_remote = false;
    let mut hybrid_state_dir: Option<PathBuf> = None;
    let mut coordinator_host_id: Option<String> = None;
    let mut remote_endpoint: Option<String> = None;
    let mut remote_identity_file: Option<PathBuf> = None;
    let mut json_out = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--config" => {
                let Some(v) = args.get(i + 1) else {
                    eprintln!("missing value for --config");
                    return 2;
                };
                config_path = Some(PathBuf::from(v));
                i += 2;
            }
            "--once" => {
                once = true;
                i += 1;
            }
            "--poll-ms" => {
                let Some(v) = args.get(i + 1).and_then(|s| s.parse::<u64>().ok()) else {
                    eprintln!("invalid value for --poll-ms");
                    return 2;
                };
                poll_ms = v.max(50);
                i += 2;
            }
            "--heartbeat-ms" => {
                let Some(v) = args.get(i + 1).and_then(|s| s.parse::<u64>().ok()) else {
                    eprintln!("invalid value for --heartbeat-ms");
                    return 2;
                };
                heartbeat_ms = v.max(50);
                i += 2;
            }
            "--lease-ttl-ms" => {
                let Some(v) = args.get(i + 1).and_then(|s| s.parse::<u64>().ok()) else {
                    eprintln!("invalid value for --lease-ttl-ms");
                    return 2;
                };
                lease_ttl_ms = v.max(1_000);
                i += 2;
            }
            "--app-qa-bin" => {
                let Some(v) = args.get(i + 1) else {
                    eprintln!("missing value for --app-qa-bin");
                    return 2;
                };
                app_qa_bin = PathBuf::from(v);
                i += 2;
            }
            "--journal-dir" => {
                let Some(v) = args.get(i + 1) else {
                    eprintln!("missing value for --journal-dir");
                    return 2;
                };
                journal_dir = Some(PathBuf::from(v));
                i += 2;
            }
            "--encrypted-remote" => {
                encrypted_remote = true;
                i += 1;
            }
            "--hybrid-state-dir" => {
                let Some(v) = args.get(i + 1) else {
                    eprintln!("missing value for --hybrid-state-dir");
                    return 2;
                };
                hybrid_state_dir = Some(PathBuf::from(v));
                i += 2;
            }
            "--coordinator-host-id" => {
                let Some(v) = args.get(i + 1) else {
                    eprintln!("missing value for --coordinator-host-id");
                    return 2;
                };
                coordinator_host_id = Some(v.clone());
                i += 2;
            }
            "--remote-endpoint" => {
                let Some(v) = args.get(i + 1) else {
                    eprintln!("missing value for --remote-endpoint");
                    return 2;
                };
                remote_endpoint = Some(v.clone());
                i += 2;
            }
            "--remote-identity-file" => {
                let Some(v) = args.get(i + 1) else {
                    eprintln!("missing value for --remote-identity-file");
                    return 2;
                };
                remote_identity_file = Some(PathBuf::from(v));
                i += 2;
            }
            "--json" => {
                json_out = true;
                i += 1;
            }
            "-h" | "--help" => {
                print!("{USAGE}");
                return 0;
            }
            unknown => {
                eprintln!("unknown flag for run: {unknown}");
                return 2;
            }
        }
    }

    if !encrypted_remote
        && (hybrid_state_dir.is_some()
            || coordinator_host_id.is_some()
            || remote_endpoint.is_some()
            || remote_identity_file.is_some())
    {
        eprintln!(
            "--hybrid-state-dir, --coordinator-host-id, --remote-endpoint, and --remote-identity-file require explicit --encrypted-remote opt-in"
        );
        return 2;
    }

    let path = config_path.unwrap_or_else(default_config_path);
    let cfg = match load_config(&path) {
        Ok(c) => c,
        Err(err) => {
            eprintln!(
                "failed to load config: {}",
                af_redact::redact_sensitive_text(&err.to_string())
            );
            return 1;
        }
    };
    let secret_tok = cfg.bearer_token.clone();

    let mut opts = RunOptions::from_config_path(&path);
    opts.once = once;
    opts.poll_interval = Duration::from_millis(poll_ms);
    opts.heartbeat_interval = Duration::from_millis(heartbeat_ms);
    opts.lease_ttl_ms = lease_ttl_ms;
    if let Some(jdir) = journal_dir {
        opts.journal_dir = jdir;
    }

    let runner = if encrypted_remote {
        if is_class_b_disabled() {
            eprintln!(
                "encrypted-remote transport failed: {ENCRYPTED_REMOTE_TRANSPORT_DISABLED_CODE}"
            );
            return 4;
        }
        let (Some(state_dir), Some(coord_id), Some(endpoint), Some(identity_path)) = (
            hybrid_state_dir,
            coordinator_host_id,
            remote_endpoint,
            remote_identity_file,
        ) else {
            eprintln!(
                "--encrypted-remote requires --hybrid-state-dir, --coordinator-host-id, --remote-endpoint, and --remote-identity-file\n{USAGE}"
            );
            return 2;
        };
        let store = match load_trust_store(&state_dir) {
            Ok(s) => s,
            Err(err) => {
                eprintln!(
                    "encrypted-remote trust store rejected: {}",
                    sanitize_secret_text(&err.to_string(), &[secret_tok.as_str()])
                );
                return 4;
            }
        };
        let verified = match verify_hybrid_trust_store_for_qa_node(
            &store,
            &cfg.node_id,
            &coord_id,
            &cfg.project_ids,
        ) {
            Ok(v) => v,
            Err(err) => {
                eprintln!(
                    "encrypted-remote session rejected: {}",
                    sanitize_secret_text(&err.to_string(), &[secret_tok.as_str()])
                );
                return 4;
            }
        };
        let identity = match load_remote_identity_file(&identity_path, &store, &verified) {
            Ok(id) => id,
            Err(err) => {
                eprintln!(
                    "encrypted-remote identity rejected: {}",
                    sanitize_secret_text(&err.to_string(), &[secret_tok.as_str()])
                );
                return 4;
            }
        };
        let channel = match HttpEncryptedRemoteChannel::new(&endpoint) {
            Ok(ch) => Arc::new(ch),
            Err(err) => {
                eprintln!(
                    "encrypted-remote endpoint rejected: {}",
                    sanitize_secret_text(&err.to_string(), &[secret_tok.as_str()])
                );
                return 2;
            }
        };
        let transport_cfg =
            EncryptedRemoteTransportConfig::opt_in(verified.coordinator_host_id().to_string());
        let transport = Arc::new(EncryptedRemoteTransport::new(
            identity,
            transport_cfg,
            channel,
        ));
        match QaNodeRunner::with_coordinator_transport(
            cfg,
            verified.coordinator_host_id(),
            transport,
            Arc::new(SystemDeviceProbe::default()),
            Arc::new(AppQaCliExecutor::new(app_qa_bin)),
            opts,
        ) {
            Ok(r) => r,
            Err(err) => {
                eprintln!(
                    "failed to initialize encrypted-remote runner: {}",
                    sanitize_secret_text(&err.to_string(), &[secret_tok.as_str()])
                );
                return runner_error_exit_code(&err);
            }
        }
    } else {
        match QaNodeRunner::new(
            cfg,
            Arc::new(SystemDeviceProbe::default()),
            Arc::new(AppQaCliExecutor::new(app_qa_bin)),
            opts,
        ) {
            Ok(r) => r,
            Err(err) => {
                eprintln!(
                    "failed to initialize runner: {}",
                    sanitize_secret_text(&err.to_string(), &[secret_tok.as_str()])
                );
                return runner_error_exit_code(&err);
            }
        }
    };

    if once {
        match runner.run_once().await {
            Ok(outcome) => {
                if json_out {
                    if let Ok(line) = serde_json::to_string_pretty(&outcome) {
                        println!("{line}");
                    }
                } else {
                    println!("{outcome:?}");
                }
                run_once_exit_code(&outcome)
            }
            Err(err) => {
                eprintln!(
                    "run failed: {}",
                    sanitize_secret_text(&err.to_string(), &[secret_tok.as_str()])
                );
                runner_error_exit_code(&err)
            }
        }
    } else {
        match runner.run_loop().await {
            Ok(()) => 0,
            Err(err) => {
                eprintln!(
                    "run loop failed: {}",
                    sanitize_secret_text(&err.to_string(), &[secret_tok.as_str()])
                );
                runner_error_exit_code(&err)
            }
        }
    }
}

fn default_hybrid_state_dir() -> PathBuf {
    default_config_path()
        .parent()
        .map(|p| p.join("hybrid"))
        .unwrap_or_else(|| PathBuf::from("hybrid"))
}

fn cmd_hybrid_status(args: &[String]) -> u8 {
    let mut state_dir: Option<PathBuf> = None;
    let mut json_out = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--state-dir" => {
                let Some(v) = args.get(i + 1) else {
                    eprintln!("missing value for --state-dir");
                    return 2;
                };
                state_dir = Some(PathBuf::from(v));
                i += 2;
            }
            "--json" => {
                json_out = true;
                i += 1;
            }
            "-h" | "--help" => {
                print!("{USAGE}");
                return 0;
            }
            unknown => {
                eprintln!("unknown flag for hybrid-status: {unknown}");
                return 2;
            }
        }
    }
    let dir = state_dir.unwrap_or_else(default_hybrid_state_dir);
    let report = match inspect_hybrid_state_dir(&dir) {
        Ok(r) => r,
        Err(err) => {
            eprintln!("hybrid-status failed: {err}");
            return 1;
        }
    };
    if json_out {
        if let Ok(line) = serde_json::to_string_pretty(&report) {
            println!("{line}");
        }
    } else {
        println!(
            "hybrid: state_dir={} state_present={} power={:?} connection_generation={} committed_evidence_bytes={} active_leases={} coordinators={} journals={} fixed_executors={}",
            report.state_dir,
            report.state_present,
            report.power_state,
            report.connection_generation,
            report.committed_evidence_bytes,
            report.active_lease_ids.len(),
            report.coordinator_dirs,
            report.journal_total,
            report.fixed_executors.join(",")
        );
    }
    0
}

fn cmd_hybrid_enroll(args: &[String]) -> u8 {
    let mut state_dir: Option<PathBuf> = None;
    let mut trust_store_path: Option<PathBuf> = None;
    let mut json_out = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--state-dir" => {
                let Some(v) = args.get(i + 1) else {
                    eprintln!("missing value for --state-dir");
                    return 2;
                };
                state_dir = Some(PathBuf::from(v));
                i += 2;
            }
            "--trust-store" => {
                let Some(v) = args.get(i + 1) else {
                    eprintln!("missing value for --trust-store");
                    return 2;
                };
                trust_store_path = Some(PathBuf::from(v));
                i += 2;
            }
            "--json" => {
                json_out = true;
                i += 1;
            }
            "-h" | "--help" => {
                print!("{USAGE}");
                return 0;
            }
            unknown => {
                eprintln!("unknown flag for hybrid-enroll: {unknown}");
                return 2;
            }
        }
    }
    let (Some(state_dir), Some(trust_store_path)) = (state_dir, trust_store_path) else {
        eprintln!("hybrid-enroll requires --state-dir and --trust-store\n{USAGE}");
        return 2;
    };
    let raw = match std::fs::read_to_string(&trust_store_path) {
        Ok(content) => content,
        Err(err) => {
            eprintln!("failed to read trust store: {err}");
            return 1;
        }
    };
    let store: HybridTrustStore = match serde_json::from_str(&raw) {
        Ok(parsed) => parsed,
        Err(err) => {
            eprintln!("failed to parse trust store: {err}");
            return 2;
        }
    };
    let enrolled_path = match enroll_trust_store_locked(&state_dir, &store) {
        Ok(path) => path,
        Err(err) => {
            eprintln!("hybrid-enroll failed: {err}");
            return 1;
        }
    };
    if json_out {
        let payload = serde_json::json!({
            "stateDir": state_dir.display().to_string(),
            "trustStorePath": enrolled_path.display().to_string(),
            "localNodeId": store.local_node_id,
            "approvedNodeCount": store.approved_nodes.len(),
        });
        if let Ok(line) = serde_json::to_string_pretty(&payload) {
            println!("{line}");
        }
    } else {
        println!(
            "hybrid-enroll: state_dir={} local_node={} approved_nodes={}",
            state_dir.display(),
            store.local_node_id,
            store.approved_nodes.len()
        );
    }
    0
}

fn cmd_hybrid_session(args: &[String]) -> u8 {
    let mut state_dir: Option<PathBuf> = None;
    let mut rotate_session_id: Option<String> = None;
    let mut revoke = false;
    let mut node_id: Option<String> = None;
    let mut json_out = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--state-dir" => {
                let Some(v) = args.get(i + 1) else {
                    eprintln!("missing value for --state-dir");
                    return 2;
                };
                state_dir = Some(PathBuf::from(v));
                i += 2;
            }
            "--rotate" => {
                let Some(v) = args.get(i + 1) else {
                    eprintln!("missing value for --rotate");
                    return 2;
                };
                rotate_session_id = Some(v.clone());
                i += 2;
            }
            "--revoke" => {
                revoke = true;
                i += 1;
            }
            "--node-id" => {
                let Some(v) = args.get(i + 1) else {
                    eprintln!("missing value for --node-id");
                    return 2;
                };
                node_id = Some(v.clone());
                i += 2;
            }
            "--json" => {
                json_out = true;
                i += 1;
            }
            "-h" | "--help" => {
                print!("{USAGE}");
                return 0;
            }
            unknown => {
                eprintln!("unknown flag for hybrid-session: {unknown}");
                return 2;
            }
        }
    }
    let Some(state_dir) = state_dir else {
        eprintln!("hybrid-session requires --state-dir\n{USAGE}");
        return 2;
    };
    if rotate_session_id.is_some() == revoke {
        eprintln!("hybrid-session requires exactly one of --rotate or --revoke\n{USAGE}");
        return 2;
    }
    let session = match rotate_session_id {
        Some(new_id) => rotate_trust_store_auth_session_locked(&state_dir, new_id, node_id),
        None => revoke_trust_store_auth_session_locked(&state_dir),
    };
    let session = match session {
        Ok(s) => s,
        Err(err) => {
            eprintln!("hybrid-session failed: {err}");
            return 1;
        }
    };
    if json_out {
        if let Ok(line) = serde_json::to_string_pretty(&session) {
            println!("{line}");
        }
    } else {
        println!(
            "hybrid-session: auth_session={} node={} active={}",
            session.auth_session_id, session.node_id, session.active
        );
    }
    0
}

fn cmd_hybrid_exec(args: &[String]) -> u8 {
    let mut state_dir: Option<PathBuf> = None;
    let mut request_path: Option<PathBuf> = None;
    let mut json_out = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--state-dir" => {
                let Some(v) = args.get(i + 1) else {
                    eprintln!("missing value for --state-dir");
                    return 2;
                };
                state_dir = Some(PathBuf::from(v));
                i += 2;
            }
            "--request" => {
                let Some(v) = args.get(i + 1) else {
                    eprintln!("missing value for --request");
                    return 2;
                };
                request_path = Some(PathBuf::from(v));
                i += 2;
            }
            "--json" => {
                json_out = true;
                i += 1;
            }
            "-h" | "--help" => {
                print!("{USAGE}");
                return 0;
            }
            unknown => {
                eprintln!("unknown flag for hybrid-exec: {unknown}");
                return 2;
            }
        }
    }
    let (Some(state_dir), Some(request_path)) = (state_dir, request_path) else {
        eprintln!("hybrid-exec requires --state-dir and --request\n{USAGE}");
        return 2;
    };
    let raw = match std::fs::read_to_string(&request_path) {
        Ok(content) => content,
        Err(err) => {
            eprintln!("failed to read hybrid request: {err}");
            return 1;
        }
    };
    let input: HybridExecInput = match serde_json::from_str(&raw) {
        Ok(parsed) => parsed,
        Err(err) => {
            eprintln!("failed to parse hybrid request: {err}");
            return 2;
        }
    };
    let (result, committed_bytes) =
        match HybridNodeRuntime::execute_locked_in_state_dir(&state_dir, input) {
            Ok(out) => out,
            Err(err) => {
                eprintln!("hybrid-exec failed: {err}");
                return 1;
            }
        };
    if json_out {
        let payload = serde_json::json!({
            "leaseId": result.report.lease_id,
            "nodeId": result.assignment.node_id,
            "executor": result.report.executor.as_str(),
            "verdict": result.report.verdict.as_str(),
            "isAfRunDone": result.report.is_af_run_done,
            "journalPath": result.journal_path.display().to_string(),
            "verifiedEvidenceCount": result.verified_evidence.len(),
            "committedEvidenceBytes": committed_bytes,
        });
        if let Ok(line) = serde_json::to_string_pretty(&payload) {
            println!("{line}");
        }
    } else {
        println!(
            "hybrid-exec: lease={} node={} executor={} verdict={} is_af_run_done={} verified_evidence={} committed_evidence_bytes={}",
            result.report.lease_id,
            result.assignment.node_id,
            result.report.executor.as_str(),
            result.report.verdict.as_str(),
            result.report.is_af_run_done,
            result.verified_evidence.len(),
            committed_bytes
        );
    }
    0
}

fn runner_error_exit_code(err: &RunnerError) -> u8 {
    match err {
        RunnerError::Config(_) => 2,
        RunnerError::HygieneBlocked(_) => 3,
        RunnerError::Journal(_) => 5,
        RunnerError::Client(ClientError::Unauthorized { .. } | ClientError::Forbidden { .. }) => 4,
        RunnerError::Client(ClientError::Transport(_)) => 75,
        RunnerError::Client(_) => 1,
    }
}
