#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use af_qa_node::client::ClientError;
use af_qa_node::config::{default_config_path, load_config, sanitize_secret_text};
use af_qa_node::executor::AppQaCliExecutor;
use af_qa_node::probe::SystemDeviceProbe;
use af_qa_node::runner::{
    DEFAULT_HEARTBEAT_MS, DEFAULT_LEASE_TTL_MS, DEFAULT_POLL_MS, PairParams, QaNodeRunner,
    RunOnceOutcome, RunOptions, RunnerError, run_pair, run_status,
};

const USAGE: &str = "\
Usage:
  qa-node pair --url <desk-url> --code <pair-code> --node-id <id> [--config <path>] [--device-name <name>] [--project-id <id>]... [--platform <android|ios>]... [--json]
  qa-node status [--config <path>] [--json]
  qa-node run [--config <path>] [--once] [--poll-ms <ms>] [--heartbeat-ms <ms>] [--lease-ttl-ms <ms>] [--app-qa-bin <path>] [--journal-dir <path>] [--json]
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

    let runner = match QaNodeRunner::new(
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
                match outcome {
                    RunOnceOutcome::HygieneBlocked { .. } => 3,
                    RunOnceOutcome::ArtifactUploadFailed { .. } => 6,
                    _ => 0,
                }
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
