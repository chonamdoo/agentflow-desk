#![forbid(unsafe_code)]

use std::fs;
use std::io::{self, BufRead};
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

use af_skill_bundle::tree::sha256_lower_hex;
use serde_json::{Value, json};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn emit(value: Value) {
    println!("{value}");
}

fn server_entry(provider: &str, record: &Value, name: &str) -> Result<Value> {
    match provider {
        "agy" | "grok" => {
            for line in record["stdin"].as_array().unwrap().iter().rev() {
                let message: Value = serde_json::from_str(line.as_str().unwrap())?;
                if message["method"] == "session/new" {
                    return Ok(message["params"]["mcpServers"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .find(|s| s["name"] == name)
                        .cloned()
                        .unwrap_or_default());
                }
            }
        }
        "claude" => {
            for config in record["mcpConfigs"].as_array().unwrap() {
                let cfg: Value = serde_json::from_str(config["content"].as_str().unwrap())?;
                if !cfg["mcpServers"][name].is_null() {
                    return Ok(cfg["mcpServers"][name].clone());
                }
            }
        }
        _ => {
            let mut server = Value::Null;
            let prefix = format!("mcp_servers.{name}.");
            for arg in record["argv"].as_array().unwrap() {
                if let Some((key, value)) = arg
                    .as_str()
                    .unwrap()
                    .strip_prefix(&prefix)
                    .and_then(|s| s.split_once('='))
                {
                    server[key] = serde_json::from_str(value)?;
                }
            }
            return Ok(server);
        }
    }
    Ok(Value::Null)
}

#[tokio::main(flavor = "current_thread")]
async fn fetch_skill(server: &Value) -> Result<String> {
    let mut child = Command::new(server["command"].as_str().ok_or("missing command")?)
        .args(serde_json::from_value::<Vec<String>>(
            server["args"].clone(),
        )?)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let request = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"skills_get","arguments":{"id":"codebase-design"}}});
    let out = tokio::time::timeout(Duration::from_secs(10), async {
        child
            .stdin
            .take()
            .unwrap()
            .write_all(format!("{request}\n").as_bytes())
            .await?;
        child.wait_with_output().await
    })
    .await??;
    if !out.status.success() {
        return Err(format!("skill server exited {}", out.status).into());
    }
    let reply: Value = serde_json::from_slice(&out.stdout)?;
    let text = reply["result"]["content"][0]["text"]
        .as_str()
        .ok_or("missing skill text")?;
    Ok(sha256_lower_hex(text.as_bytes()))
}

fn save_record(config: &Value, provider: &str, record: &mut Value) -> Result<()> {
    if config["fetch"] == true {
        let mut fetch = || -> Result<()> {
            record["skillServer"] = server_entry(provider, record, "af_skills")?;
            if !record["skillServer"].is_null() {
                record["fetchedDigest"] = json!(fetch_skill(&record["skillServer"])?);
            }
            Ok(())
        };
        if let Err(err) = fetch() {
            record["skillFetchError"] = json!(err.to_string());
        }
    }
    let path = Path::new(config["record"].as_str().unwrap());
    fs::write(path.with_extension("tmp"), serde_json::to_vec(record)?)?;
    fs::rename(path.with_extension("tmp"), path)?;
    Ok(())
}

#[tokio::main(flavor = "current_thread")]
async fn probe_rpc(url: &str, authorization: &str, method: &str, params: Value) -> Result<Value> {
    use http_body_util::{BodyExt, Full};
    use hyper_util::rt::TokioIo;
    let uri: http::Uri = url.parse()?;
    let port = uri.port_u16().ok_or("missing port")?;
    let socket = tokio::net::TcpStream::connect(("127.0.0.1", port)).await?;
    let (mut sender, connection) =
        hyper::client::conn::http1::handshake(TokioIo::new(socket)).await?;
    tokio::spawn(connection);
    let request = http::Request::post(uri.path())
        .header("host", format!("127.0.0.1:{port}"))
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .header("mcp-protocol-version", "2025-06-18")
        .header("authorization", authorization)
        .body(Full::new(bytes::Bytes::from(serde_json::to_vec(&json!({
            "jsonrpc":"2.0", "id":1, "method":method, "params":params
        }))?)))?;
    let response = sender.send_request(request).await?;
    assert!(response.status().is_success());
    Ok(serde_json::from_slice(
        &response.into_body().collect().await?.to_bytes(),
    )?)
}

fn provider_reply(
    config: &Value,
    provider: &str,
    record: &mut Value,
    prompt: &str,
) -> Result<String> {
    let Some(name) = config["probe"].as_str() else {
        save_record(config, provider, record)?;
        return Ok(format!("ok-from-fake-{provider}"));
    };
    let server = server_entry(provider, record, name)?;
    let mut observed = json!({"provider":provider});
    if let Some(url) = server["url"].as_str() {
        let auth = match provider {
            "codex" => {
                if name == "afdesk_harness" {
                    assert_eq!(server["enabled_tools"], json!(["report_harness_issue"]));
                }
                format!(
                    "Bearer {}",
                    std::env::var(
                        server["bearer_token_env_var"]
                            .as_str()
                            .ok_or("missing token variable")?
                    )?
                )
            }
            "claude" => {
                if name == "afdesk_harness" {
                    let args = record["argv"].as_array().unwrap();
                    assert!(args.windows(2).any(|pair| {
                        pair[0] == "--allowedTools"
                            && pair[1]
                                .as_str()
                                .unwrap()
                                .split(',')
                                .any(|t| t == "mcp__afdesk_harness__report_harness_issue")
                    }));
                }
                match server["headers"]["Authorization"]
                    .as_str()
                    .ok_or("missing authorization")?
                {
                    "Bearer ${AFDESK_ROOM_ROUTE_TOKEN}" => {
                        format!("Bearer {}", std::env::var("AFDESK_ROOM_ROUTE_TOKEN")?)
                    }
                    auth => auth.to_owned(),
                }
            }
            _ => server["headers"]
                .as_array()
                .unwrap()
                .iter()
                .find(|h| {
                    h["name"]
                        .as_str()
                        .unwrap()
                        .eq_ignore_ascii_case("authorization")
                })
                .and_then(|h| h["value"].as_str())
                .ok_or("missing ACP authorization")?
                .to_owned(),
        };
        let rpc = |method, params| probe_rpc(url, &auth, method, params);
        let tools = rpc("tools/list", json!({}))?["result"]["tools"].clone();
        if name == "afdesk" {
            assert!(prompt.contains("room_route"));
            assert!(
                ["<room_control", "<handoff", "<action_proposal"]
                    .iter()
                    .all(|tag| !prompt.contains(tag))
            );
            let proposal = tools
                .as_array()
                .unwrap()
                .iter()
                .find(|tool| tool["name"] == "propose_next_actions")
                .ok_or("missing propose_next_actions")?;
            observed["proposalGuidance"] = proposal["description"].clone();
            observed["descriptor"] = tools
                .as_array()
                .unwrap()
                .iter()
                .find(|t| t["name"] == "room_route")
                .ok_or("missing room_route")?
                .clone();
            observed["result"] = rpc("tools/call", json!({"name":"room_route","arguments":{"action":"ask_owner","reason":"Review routing"}}))?["result"].clone();
        } else {
            observed["reportPort"] = json!(url.parse::<http::Uri>()?.port_u16());
            if let Some(port) = config["deskPort"].as_u64() {
                let result = std::net::TcpStream::connect((
                    std::net::Ipv4Addr::LOCALHOST,
                    u16::try_from(port)?,
                ));
                observed["deskConnectDenied"] =
                    json!(result.is_err_and(|err| err.kind() == io::ErrorKind::PermissionDenied));
            }
            observed["tools"] = tools;
            observed["denied"] = rpc("tools/call", json!({"name":"desk_snapshot","arguments":{}}))?
                ["error"]["data"]["code"]
                .clone();
            let args = json!({"category":"environment","summary":"CLI unavailable","tool_name":"provider_probe",
                "evidence":format!("missing binary {} {}", config["testToken"].as_str().unwrap(), auth.strip_prefix("Bearer ").unwrap())});
            observed["call"] = rpc(
                "tools/call",
                json!({"name":"report_harness_issue","arguments":args}),
            )?;
        }
    }
    Ok(observed.to_string())
}

fn agy(config: &Value, provider: &str, record: &mut Value) -> Result<()> {
    for line in io::stdin().lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let msg: Value = serde_json::from_str(&line)?;
        record["stdin"].as_array_mut().unwrap().push(json!(line));
        let Some(method) = msg["method"].as_str() else {
            continue;
        };
        if msg["id"].is_null() {
            continue;
        }
        let result = match method {
            "session/set_mode" if config["probe"].is_string() => {
                json!({"modeId":msg["params"]["modeId"]})
            }
            "session/set_config_option" if config["probe"].is_string() => json!({"configOptions":[{
                "id":msg["params"]["configId"], "type":"select", "currentValue":msg["params"]["value"]
            }]}),
            "session/prompt" => {
                let reply = provider_reply(
                    config,
                    provider,
                    record,
                    &msg["params"]["prompt"].to_string(),
                )?;
                emit(json!({"jsonrpc":"2.0","method":"session/update","params":{
                    "sessionId":msg["params"]["sessionId"],"update":{"sessionUpdate":"agent_message_chunk",
                    "content":{"type":"text","text":reply}}}}));
                json!({"stopReason":"end_turn"})
            }
            _ => config["responses"]
                .get(method)
                .cloned()
                .unwrap_or(json!({})),
        };
        emit(json!({"jsonrpc":"2.0","id":msg["id"],"result":result}));
        if method == "session/close" {
            break;
        }
    }
    Ok(())
}

fn take_piped_text(argv: &mut Vec<String>) -> Result<()> {
    if argv.iter().any(|arg| arg == "--input-format") {
        return Ok(());
    }
    let exec = argv.iter().any(|arg| arg == "exec") && argv.last().is_some_and(|arg| arg == "-");
    let print = argv
        .iter()
        .position(|arg| arg == "-p")
        .filter(|_| !exec && !argv.iter().any(|arg| arg == "--"))
        .filter(|at| argv.get(at + 1).is_none_or(|next| next.starts_with("--")));
    if print.is_none() && !exec {
        return Ok(());
    }
    let text = io::read_to_string(io::stdin())?;
    if text.is_empty() {
        eprintln!("fake cli: empty input");
        std::process::exit(97);
    }
    match print {
        Some(at) => argv.insert(at + 1, text),
        None => {
            argv.pop();
            argv.push(text);
        }
    }
    Ok(())
}

fn main() -> Result<()> {
    let exe = std::env::current_exe()?;
    let config: Value = serde_json::from_slice(&fs::read(exe.with_extension("json"))?)?;
    let mut provider = config["provider"].as_str().unwrap();
    if provider == "hold" {
        let gate = fs::File::open(exe.with_extension("hold"))?;
        gate.lock_shared()?;
        return Ok(());
    }
    let mut argv: Vec<_> = std::env::args().skip(1).collect();
    take_piped_text(&mut argv)?;
    let mut record = json!({"argv":argv,"stdin":[],"mcpConfigs":[]});
    if provider == "probe" {
        provider = if argv.iter().any(|arg| arg == "acp") {
            "agy"
        } else if argv.iter().any(|arg| arg == "exec") {
            "codex"
        } else {
            "claude"
        };
    }
    if provider == "planner" && !argv.iter().any(|s| s == "-p") {
        emit(json!({"type":"thread.started","thread_id":"planner"}));
        emit(
            json!({"type":"item.completed","item":{"type":"agent_message","text":
            "<subagent_plan>{\"tasks\":[{\"slot\":0,\"task\":\"Inspect the pinned release\"}]}</subagent_plan>"}}),
        );
        emit(json!({"type":"turn.completed","usage":{"input_tokens":1,"output_tokens":1}}));
        return Ok(());
    }
    if provider == "planner" {
        provider = "claude";
    }
    if provider == "agy" || provider == "grok" {
        return agy(&config, provider, &mut record);
    }
    let value_after = |flag| {
        argv.windows(2)
            .rfind(|p| p[0] == flag)
            .map(|p| p[1].as_str())
    };
    for pair in argv.windows(2).filter(|p| p[0] == "--mcp-config") {
        let content = if pair[1].starts_with('{') {
            pair[1].clone()
        } else {
            fs::read_to_string(&pair[1])?
        };
        record["mcpConfigs"]
            .as_array_mut()
            .unwrap()
            .push(json!({"path":pair[1],"content":content}));
    }
    if provider == "capture" {
        let mut servers = serde_json::Map::new();
        for item in record["mcpConfigs"].as_array().unwrap() {
            let config: Value = serde_json::from_str(item["content"].as_str().unwrap())?;
            if let Some(entries) = config["mcpServers"].as_object() {
                servers.extend(entries.clone());
            }
        }
        let stdin_prompt = if value_after("--input-format") == Some("stream-json") {
            let mut extracted = None;
            if let Some(Ok(line)) = io::stdin().lock().lines().next() {
                if let Ok(parsed) = serde_json::from_str::<Value>(&line) {
                    if let Some(text) = parsed.pointer("/message/content").and_then(Value::as_str) {
                        extracted = Some(text.to_string());
                    } else if let Some(parts) =
                        parsed.pointer("/message/content").and_then(Value::as_array)
                    {
                        let joined = parts
                            .iter()
                            .filter_map(|p| p.get("text").and_then(Value::as_str))
                            .collect::<Vec<_>>()
                            .join("\n");
                        if !joined.is_empty() {
                            extracted = Some(joined);
                        }
                    }
                }
                if extracted.is_none() && !line.is_empty() {
                    extracted = Some(line);
                }
            }
            extracted
        } else {
            None
        };
        let prompt = stdin_prompt.unwrap_or_else(|| {
            value_after("-p")
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    argv.last()
                        .map(String::as_str)
                        .filter(|s| !s.starts_with('-'))
                })
                .unwrap_or_default()
                .to_string()
        });
        let mut capture = json!({"prompt":prompt,"instructions":value_after("--append-system-prompt").unwrap_or_default(),"mcpServers":servers});
        save_record(&config, provider, &mut capture)?;
        emit(json!({"type":"system","subtype":"init","session_id":"cl-e2e-1"}));
        emit(json!({"type":"assistant","message":{"content":[{"type":"text","text":"ok"}]}}));
        emit(json!({"type":"result","subtype":"success","result":"ok"}));
        return Ok(());
    }
    if config["probe"].is_null()
        && let Some(line) = io::stdin().lock().lines().next()
    {
        record["stdin"] = json!([line?]);
    }
    let reply = provider_reply(&config, provider, &mut record, &argv.join(" "))?;
    if provider == "claude" {
        emit(json!({"type":"result","subtype":"success","result":reply}));
    } else {
        emit(json!({"type":"thread.started","thread_id":"fake-codex-thread-1"}));
        emit(json!({"type":"item.completed","item":{"type":"agent_message","text":reply}}));
        emit(
            json!({"type":"turn.completed","usage":{"input_tokens":120,"cached_input_tokens":0,"output_tokens":12}}),
        );
    }
    Ok(())
}
