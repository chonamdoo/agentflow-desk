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

fn skill_server(provider: &str, record: &Value) -> Result<Value> {
    match provider {
        "agy" => {
            for line in record["stdin"].as_array().unwrap().iter().rev() {
                let message: Value = serde_json::from_str(line.as_str().unwrap())?;
                if message["method"] == "session/new" {
                    return Ok(message["params"]["mcpServers"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .find(|s| s["name"] == "af_skills")
                        .cloned()
                        .unwrap_or_default());
                }
            }
        }
        "claude" => {
            for config in record["mcpConfigs"].as_array().unwrap() {
                let cfg: Value = serde_json::from_str(config["content"].as_str().unwrap())?;
                if !cfg["mcpServers"]["af_skills"].is_null() {
                    return Ok(cfg["mcpServers"]["af_skills"].clone());
                }
            }
        }
        _ => {
            let mut server = Value::Null;
            for arg in record["argv"].as_array().unwrap() {
                if let Some((key, value)) = arg
                    .as_str()
                    .unwrap()
                    .strip_prefix("mcp_servers.af_skills.")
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
    let request = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"skills_get","arguments":{"name":"tdd"}}});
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
            record["skillServer"] = skill_server(provider, record)?;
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

fn agy(config: &Value, record: &mut Value) -> Result<()> {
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
            "session/prompt" => {
                emit(json!({"jsonrpc":"2.0","method":"session/update","params":{
                    "sessionId":msg["params"]["sessionId"],"update":{"sessionUpdate":"agent_message_chunk",
                    "content":{"type":"text","text":"ok-from-fake-agy"}}}}));
                save_record(config, "agy", record)?;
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

fn main() -> Result<()> {
    let exe = std::env::current_exe()?;
    let config: Value = serde_json::from_slice(&fs::read(exe.with_extension("json"))?)?;
    let mut provider = config["provider"].as_str().unwrap();
    let argv: Vec<_> = std::env::args().skip(1).collect();
    let mut record = json!({"argv":argv,"stdin":[],"mcpConfigs":[]});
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
    if provider == "agy" {
        return agy(&config, &mut record);
    }
    let value_after = |flag| {
        argv.windows(2)
            .rfind(|p| p[0] == flag)
            .map(|p| p[1].as_str())
    };
    if provider == "capture" {
        let servers = match value_after("--mcp-config").filter(|p| Path::new(p).is_file()) {
            Some(path) => serde_json::from_slice::<Value>(&fs::read(path)?)?["mcpServers"].clone(),
            None => json!({}),
        };
        let prompt = value_after("-p")
            .filter(|s| !s.is_empty())
            .or_else(|| {
                argv.last()
                    .map(String::as_str)
                    .filter(|s| !s.starts_with('-'))
            })
            .unwrap_or_default();
        let mut capture = json!({"prompt":prompt,"instructions":value_after("--append-system-prompt").unwrap_or_default(),"mcpServers":servers});
        save_record(&config, provider, &mut capture)?;
        emit(json!({"type":"system","subtype":"init","session_id":"cl-e2e-1"}));
        emit(json!({"type":"assistant","message":{"content":[{"type":"text","text":"ok"}]}}));
        emit(json!({"type":"result","subtype":"success","result":"ok"}));
        return Ok(());
    }
    if let Some(line) = io::stdin().lock().lines().next() {
        record["stdin"] = json!([line?]);
    }
    for pair in argv.windows(2).filter(|p| p[0] == "--mcp-config") {
        record["mcpConfigs"]
            .as_array_mut()
            .unwrap()
            .push(json!({"path":pair[1],"content":fs::read_to_string(&pair[1])?}));
    }
    save_record(&config, provider, &mut record)?;
    if provider == "claude" {
        emit(json!({"type":"result","subtype":"success","result":"ok-from-fake-claude"}));
    } else {
        emit(json!({"type":"thread.started","thread_id":"fake-codex-thread-1"}));
        emit(
            json!({"type":"item.completed","item":{"type":"agent_message","text":"ok-from-fake-codex"}}),
        );
        emit(
            json!({"type":"turn.completed","usage":{"input_tokens":120,"cached_input_tokens":0,"output_tokens":12}}),
        );
    }
    Ok(())
}
