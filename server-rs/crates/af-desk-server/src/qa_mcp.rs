mod descriptors;

use crate::mcp_contract::{
    err_tool_call_result, ok_tool_call_result, validate_value_against_schema,
};
use crate::mcp_marketplace_runtime::ExternalMcpScope;
use crate::providers::{ExternalMcpServer, ExternalMcpTransport, IsolationScope};
use af_journey_runner::ui_core::{Action, CompactSnapshot, UiRecording, replay::CachedUiStep};
use descriptors::{NAMES, descriptor};
use serde_json::{Value, json};
use std::io::{self, BufRead, Read, Write};

pub(crate) const NAME: &str = "afdesk_qa";

static STDIO_HOST: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

pub fn stdio_entry() -> Option<std::process::ExitCode> {
    if std::env::args_os().skip(1).eq(["qa-mcp"]) {
        return Some(match serve_stdio() {
            Ok(()) => std::process::ExitCode::SUCCESS,
            Err(_) => std::process::ExitCode::FAILURE,
        });
    }
    if !disabled()
        && let Ok(path) = std::env::current_exe()
    {
        let _ = STDIO_HOST.set(path);
    }
    None
}

fn disabled() -> bool {
    crate::mcp_schema_compat::is_class_b_disabled()
        || std::env::var("AFDESK_QA_MCP_OFF").as_deref() == Ok("1")
}

pub(crate) fn attachment(
    scope: &ExternalMcpScope<'_>,
    class_b_off: bool,
) -> Option<ExternalMcpServer> {
    if class_b_off
        || disabled()
        || scope.isolation != IsolationScope::Session
        || !scope
            .permission
            .allows_external_mcp_server(scope.provider, scope.isolation, "mutating")
    {
        return None;
    }
    Some(ExternalMcpServer {
        server_name: NAME.into(),
        display_name: NAME.into(),
        install_id: NAME.into(),
        risk_tier: "mutating".into(),
        discovered_tool_names: NAMES.iter().map(|s| s.to_string()).collect(),
        transport: ExternalMcpTransport::Stdio {
            command: STDIO_HOST.get()?.to_str()?.into(),
            args: vec!["qa-mcp".into()],
            env: Default::default(),
            secret_env_keys: Vec::new(),
            cwd: None,
        },
    })
}

fn snapshot(s: CompactSnapshot) -> Value {
    json!({"snapshot":s.snapshot,"nodeCount":s.node_count,"foldedCount":s.folded_count})
}

fn call(state: &mut Option<UiRecording>, name: &str, args: &Value) -> Result<Value, String> {
    let string = |k: &str| args[k].as_str().ok_or_else(|| format!("missing {k}"));
    if name == "qa_record_start" {
        if state.is_some() {
            return Err("recording already active".into());
        }
        let lease = string("lease_id")?.into();
        let commit = string("commit_sha")?.into();
        let logs = args["logs"].as_str().unwrap_or_default();
        let recording = match (args.get("nodes"), args["dom_json"].as_str()) {
            (Some(nodes), None) => UiRecording::start(
                lease,
                commit,
                serde_json::from_value(nodes.clone()).map_err(|_| "invalid nodes")?,
                logs,
            )?,
            (None, Some(dom)) => UiRecording::from_dom(
                lease,
                commit,
                &serde_json::from_str(dom).map_err(|_| "invalid DOM JSON")?,
                logs,
            )?,
            _ => return Err("expected exactly one snapshot source".into()),
        };
        let result = snapshot(recording.snapshot()?);
        *state = Some(recording);
        return Ok(result);
    }
    if name == "qa_replay" {
        let replay = CachedUiStep {
            lease_id: string("lease_id")?.into(),
            commit_sha: string("commit_sha")?.into(),
            cache_sha256: string("cache_sha256")?.into(),
            nodes: args
                .get("nodes")
                .cloned()
                .map(serde_json::from_value)
                .transpose()
                .map_err(|_| "invalid nodes")?,
        };
        return Ok(json!({"operations":replay.replay(string("bundle_json")?.as_bytes())?}));
    }
    let recording = state.as_mut().ok_or("no active recording")?;
    match name {
        "qa_snapshot" => Ok(snapshot(recording.snapshot()?)),
        "qa_act" => {
            let action = match (string("action")?, args["value"].as_str()) {
                ("tap", None) => Action::Tap,
                ("fill", Some(v)) => Action::Fill { value: v.into() },
                ("select", Some(v)) => Action::Select { value: v.into() },
                ("press", Some(v)) => Action::Press { key: v.into() },
                _ => return Err("invalid action arguments".into()),
            };
            Ok(snapshot(recording.act(string("reference")?, action)?))
        }
        "qa_assert" => {
            recording.assert_ref(
                string("reference")?,
                args["expected_text"].as_str().map(str::to_owned),
            )?;
            Ok(json!({"matched":true}))
        }
        "qa_record_stop" => {
            let bundle = recording.bundle()?;
            let digest = af_redact::sha256_hex(bundle.as_bytes());
            *state = None;
            Ok(json!({"bundle_json":bundle,"cache_sha256":digest}))
        }
        _ => Err("unknown QA tool".into()),
    }
}

fn dispatch(state: &mut Option<UiRecording>, request: &Value) -> Option<Value> {
    let id = request.get("id")?;
    let params = &request["params"];
    let result = match request["method"].as_str() {
        Some("initialize") => {
            json!({"protocolVersion":"2025-03-26","serverInfo":{"name":NAME,"version":env!("CARGO_PKG_VERSION")},"capabilities":{"tools":{}}})
        }
        Some("ping") => json!({}),
        Some("tools/list") => {
            json!({"tools":NAMES.into_iter().filter(|_|!disabled()).filter_map(descriptor).collect::<Vec<_>>()})
        }
        Some("tools/call") => {
            let name = params["name"].as_str().unwrap_or_default();
            let Some(tool) = descriptor(name).filter(|_| !disabled()) else {
                return Some(
                    json!({"jsonrpc":"2.0","id":id,"error":{"code":-32602,"message":"Unknown QA tool"}}),
                );
            };
            let empty = json!({});
            let args = params.get("arguments").unwrap_or(&empty);
            match validate_value_against_schema(&tool["inputSchema"], args, "arguments")
                .map_err(|_| "invalid tool arguments".to_owned())
                .and_then(|()| call(state, name, args))
            {
                Ok(data) => ok_tool_call_result(name, data),
                Err(e) => err_tool_call_result(name, "QA_ERROR", &e),
            }
        }
        _ => {
            return Some(
                json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Method not found"}}),
            );
        }
    };
    Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
}

fn serve_stdio() -> io::Result<()> {
    let mut state = None;
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let mut line = Vec::new();
    loop {
        line.clear();
        let n = (&mut input)
            .take(32 * 1024 * 1024)
            .read_until(b'\n', &mut line)?;
        if n == 0 {
            return Ok(());
        }
        if line.last() != Some(&b'\n') {
            return Err(io::Error::other("invalid QA request frame"));
        }
        let reply = match serde_json::from_slice(&line) {
            Ok(request) => dispatch(&mut state, &request),
            Err(_) => Some(
                json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":"Invalid JSON"}}),
            ),
        };
        if let Some(reply) = reply {
            serde_json::to_writer(&mut output, &reply)?;
            output.write_all(b"\n")?;
            output.flush()?;
        }
    }
}
