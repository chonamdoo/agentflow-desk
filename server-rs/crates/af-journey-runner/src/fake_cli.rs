use std::collections::BTreeMap;
use std::fmt::Display;
use std::fs::{self, OpenOptions};
use std::io::{BufRead, Stdout, Write};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const SUPPORTED_PROVIDERS: [&str; 3] = ["claude", "codex", "agy"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FakeAction {
    #[default]
    Ok,
    FailExit17,
    Fail429RateLimit,
    WriteWorkspaceFile,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct FakeProviderSpec {
    pub mode: FakeAction,
    pub response_text: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct FakeScriptRule {
    pub provider: Option<String>,
    pub seq: Option<u64>,
    pub prompt_contains: Option<String>,
    pub action: FakeAction,
    pub response_text: Option<String>,
    pub file_path: Option<String>,
    pub file_content: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FakeCliStateConfig {
    pub sandbox_root: String,
    pub providers: BTreeMap<String, FakeProviderSpec>,
    pub audit_env: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InvocationRecord {
    pub seq: u64,
    pub ts_ms: u64,
    pub provider: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub account_env_key: Option<String>,
    pub instructions_text: Option<String>,
    pub prompt_text: String,
    pub resume_token: Option<String>,
    pub sandbox_flags: Vec<String>,
    pub readable_dirs: Vec<String>,
    pub mcp_targets: Vec<String>,
}

struct CliCtx<'a> {
    dir: &'a Path,
    cfg: &'a FakeCliStateConfig,
    rules: &'a [FakeScriptRule],
}

fn s(e: impl Display) -> String {
    e.to_string()
}

fn fval(args: &[String], flag: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone())
}

fn fvals(args: &[String], flag: &str) -> Vec<String> {
    let it = args.windows(2).filter(|w| w[0] == flag);
    it.map(|w| w[1].clone()).collect()
}

pub fn read_invocations_jsonl(path: &Path) -> Result<Vec<InvocationRecord>, String> {
    if !path.is_file() {
        return Ok(Vec::new());
    }
    let raw = fs::read_to_string(path).map_err(s)?;
    raw.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).map_err(s))
        .collect()
}

pub fn run_fake_cli_main(args: &[String]) -> i32 {
    let run = || -> Result<i32, String> {
        let sep = args.iter().position(|a| a == "--").unwrap_or(args.len());
        let (head, cli) = (&args[..sep], args.get(sep + 1..).unwrap_or(&[]));
        let provider = fval(head, "--provider").ok_or("missing --provider")?;
        let dir = PathBuf::from(fval(head, "--state-dir").ok_or("missing --state-dir")?);
        let raw = fs::read(dir.join("state.json")).map_err(s)?;
        let cfg: FakeCliStateConfig = serde_json::from_slice(&raw).map_err(s)?;
        let raw_r = fs::read(dir.join("fake-script.json")).ok();
        let rules: Vec<FakeScriptRule> = raw_r
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        if cfg.audit_env {
            dump_env_audit(&dir, &provider)?;
        }
        let ctx = CliCtx {
            dir: &dir,
            cfg: &cfg,
            rules: &rules,
        };
        match provider.as_str() {
            "claude" => run_claude(&ctx, cli),
            "codex" => run_codex(&ctx, cli),
            "agy" => run_agy(&ctx, cli),
            other => Err(format!("unsupported provider: {other}")),
        }
    };
    run().unwrap_or_else(|e| {
        eprintln!("fake-cli error: {e}");
        1
    })
}

fn dump_env_audit(dir: &Path, provider: &str) -> Result<(), String> {
    let mut names: Vec<String> = std::env::vars().map(|(k, _)| k).collect();
    names.sort();
    let np = dir.join(format!("env-names-{provider}.log"));
    fs::write(np, format!("{}\n", names.join("\n"))).map_err(s)?;
    let keys = "HOME PATH AFDESK_DATA_DIR HTTP_PROXY HTTPS_PROXY ALL_PROXY CLAUDE_CONFIG_DIR CODEX_HOME AGY_HOME";
    let mut paths = Vec::new();
    for k in keys.split_ascii_whitespace() {
        if let Ok(v) = std::env::var(k) {
            paths.push(format!("{k}={v}"));
        }
    }
    let pp = dir.join(format!("sandbox-paths-{provider}.log"));
    fs::write(pp, format!("{}\n", paths.join("\n"))).map_err(s)
}

fn rel_acct(provider: &str, sandbox_root: &str) -> Option<String> {
    let key = match provider {
        "claude" => "CLAUDE_CONFIG_DIR",
        "codex" => "CODEX_HOME",
        "agy" => "AGY_HOME",
        _ => return None,
    };
    let val = std::env::var(key).ok()?;
    let t = val.trim();
    if t.is_empty() {
        return None;
    }
    Some(match Path::new(t).strip_prefix(sandbox_root) {
        Ok(rel) => rel.to_string_lossy().replace('\\', "/"),
        Err(_) => "<outside-sandbox>".into(),
    })
}

impl CliCtx<'_> {
    fn record(&self, mut rec: InvocationRecord) -> Result<(u64, FakeAction, String), String> {
        let lock = self.dir.join("seq.lock");
        let mut locked = false;
        for _ in 0..400 {
            if fs::create_dir(&lock).is_ok() {
                locked = true;
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        if !locked {
            return Err("timed out acquiring seq.lock".into());
        }
        let seq_res = (|| -> Result<u64, String> {
            let sf = self.dir.join("seq.txt");
            let prev = fs::read_to_string(&sf).ok();
            let next = prev.and_then(|t| t.trim().parse::<u64>().ok()).unwrap_or(0) + 1;
            fs::write(&sf, next.to_string()).map_err(s)?;
            rec.seq = next;
            rec.ts_ms = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64;
            let line = serde_json::to_string(&rec).map_err(s)?;
            let mut f = OpenOptions::new()
                .create(true)
                .append(true)
                .open(self.dir.join("invocations.jsonl"))
                .map_err(s)?;
            writeln!(f, "{line}").map_err(s)?;
            Ok(next)
        })();
        let _ = fs::remove_dir(&lock);
        let seq = seq_res?;
        let matched = self.rules.iter().find(|r| {
            r.provider.as_deref().is_none_or(|p| p == rec.provider)
                && r.seq.is_none_or(|n| n == seq)
                && r.prompt_contains
                    .as_deref()
                    .is_none_or(|n| rec.prompt_text.contains(n))
        });
        let ok_msg = || "journey fake ok".to_string();
        let (act, reply) = match matched {
            Some(r) => (r.action, r.response_text.clone().unwrap_or_else(ok_msg)),
            None => {
                let sp = self.cfg.providers.get(&rec.provider);
                let txt = sp
                    .and_then(|x| x.response_text.clone())
                    .unwrap_or_else(ok_msg);
                (sp.map_or(FakeAction::Ok, |x| x.mode), txt)
            }
        };
        if let Some(r) = matched
            && r.action == FakeAction::WriteWorkspaceFile
        {
            let p = Path::new(r.file_path.as_deref().ok_or("missing filePath")?);
            if let Some(par) = p.parent().filter(|x| !x.as_os_str().is_empty()) {
                fs::create_dir_all(par).map_err(s)?;
            }
            fs::write(p, r.file_content.as_deref().unwrap_or("")).map_err(s)?;
        }
        Ok((seq, act, reply))
    }
}

fn emit(codex: bool, seq: u64, act: FakeAction, reply: &str) -> Result<i32, String> {
    match act {
        FakeAction::FailExit17 | FakeAction::Fail429RateLimit => {
            let (code, cx, cl) = if act == FakeAction::FailExit17 {
                (17, "simulated failure", "simulated failure")
            } else {
                (1, "429 Too Many Requests", "429 rate_limit_error")
            };
            if codex {
                eprintln!("{}", json!({"type": "error", "message": cx}));
            } else {
                println!(
                    "{}",
                    json!({"type": "result", "is_error": true, "result": cl})
                );
            }
            Ok(code)
        }
        _ if codex => {
            println!(
                "{}",
                json!({"type": "thread.started", "thread_id": format!("codex-th-{seq}")})
            );
            println!(
                "{}",
                json!({"type": "item.completed", "item": {"type": "agent_message", "text": reply}})
            );
            println!(
                r#"{{"type":"turn.completed","usage":{{"input_tokens":1,"output_tokens":1}}}}"#
            );
            Ok(0)
        }
        _ => {
            println!(
                "{}",
                json!({"type": "result", "result": reply, "session_id": format!("claude-s-{seq}")})
            );
            Ok(0)
        }
    }
}

fn run_claude(ctx: &CliCtx<'_>, args: &[String]) -> Result<i32, String> {
    let mut flags = Vec::new();
    for f in ["--permission-mode", "--allowedTools"] {
        flags.extend(fvals(args, f).into_iter().map(|v| format!("{f}={v}")));
    }
    let rec = InvocationRecord {
        provider: "claude".into(),
        model: fval(args, "--model"),
        effort: fval(args, "--effort"),
        account_env_key: rel_acct("claude", &ctx.cfg.sandbox_root),
        instructions_text: fval(args, "--append-system-prompt"),
        prompt_text: fval(args, "-p").unwrap_or_default(),
        resume_token: fval(args, "--resume"),
        sandbox_flags: flags,
        readable_dirs: fvals(args, "--add-dir"),
        mcp_targets: fvals(args, "--mcp-config"),
        ..InvocationRecord::default()
    };
    let (seq, act, reply) = ctx.record(rec)?;
    emit(false, seq, act, &reply)
}

fn run_codex(ctx: &CliCtx<'_>, args: &[String]) -> Result<i32, String> {
    let cv = fvals(args, "-c");
    let effort = cv
        .iter()
        .find_map(|v| v.strip_prefix("model_reasoning_effort="))
        .map(|e| e.trim_matches('"').into());
    let mcp = cv
        .iter()
        .filter_map(|v| {
            v.split_once(".url=")
                .map(|(_, u)| u.trim_matches('"').into())
        })
        .collect();
    let keep = |a: &&String| matches!(a.as_str(), "--search" | "--json" | "--skip-git-repo-check");
    let mut flags: Vec<String> = args.iter().filter(keep).cloned().collect();
    for f in ["-i", "--sandbox", "--enable"] {
        flags.extend(fvals(args, f).into_iter().map(|v| format!("{f}={v}")));
    }
    let prompt = args.last().cloned().unwrap_or_default();
    let rec = InvocationRecord {
        provider: "codex".into(),
        model: fval(args, "-m").or_else(|| fval(args, "--model")),
        effort,
        account_env_key: rel_acct("codex", &ctx.cfg.sandbox_root),
        instructions_text: Some(prompt.clone()),
        prompt_text: prompt,
        resume_token: fval(args, "resume"),
        sandbox_flags: flags,
        readable_dirs: fvals(args, "--add-dir"),
        mcp_targets: mcp,
        ..InvocationRecord::default()
    };
    let (seq, act, reply) = ctx.record(rec)?;
    emit(true, seq, act, &reply)
}

fn rpc(out: &mut Stdout, id: &Value, key: &str, val: Value) -> Result<(), String> {
    writeln!(out, r#"{{"jsonrpc":"2.0","id":{id},"{key}":{val}}}"#).map_err(s)?;
    out.flush().map_err(s)
}

fn run_agy(ctx: &CliCtx<'_>, args: &[String]) -> Result<i32, String> {
    let flags: Vec<String> = args.iter().filter(|a| *a == "--sandbox").cloned().collect();
    let dirs = fvals(args, "--add-dir");
    let (mut model, mut effort, mut resume, mut mcp) = (None, None, None, Vec::new());
    let (stdin, mut out) = (std::io::stdin(), std::io::stdout());
    for line in stdin.lock().lines() {
        let Ok(msg) = serde_json::from_str::<Value>(line.map_err(s)?.trim()) else {
            continue;
        };
        let (id, p, m) = (
            &msg["id"],
            &msg["params"],
            msg["method"].as_str().unwrap_or(""),
        );
        let res = match m {
            "initialize" => {
                json!({"protocolVersion":1,"agentCapabilities":{"promptCapabilities":{"image":true},"mcpCapabilities":{"http":true}}})
            }
            "session/new" | "session/load" => {
                if m == "session/load" {
                    resume = p["sessionId"].as_str().map(String::from);
                }
                if let Some(arr) = p["mcpServers"].as_array() {
                    mcp.extend(
                        arr.iter()
                            .filter_map(|x| x["url"].as_str().map(String::from)),
                    );
                }
                let sid = resume.as_deref().unwrap_or("agy-s-1");
                json!({"sessionId":sid,"modes":{"currentModeId":"default","availableModes":[{"id":"default","name":"Default"},{"id":"plan","name":"Plan"}]},"configOptions":[{"id":"thought_level","currentValue":"medium","options":[{"value":"low"},{"value":"medium"},{"value":"high"}]}]})
            }
            "session/set_model" => {
                let mv = p["modelId"].as_str().unwrap_or("default");
                model = Some(mv.into());
                json!({"models":{"currentModelId":mv}})
            }
            "session/set_config_option" => {
                let (cid, val) = (
                    p["configId"].as_str().unwrap_or(""),
                    p["value"].as_str().unwrap_or(""),
                );
                if cid == "thought_level" {
                    effort = Some(val.into());
                } else if cid == "model" {
                    model = Some(val.into());
                }
                json!({"configOptions":[{"id":cid,"currentValue":val}]})
            }
            "session/set_mode" => {
                json!({"modes":{"currentModeId":p["modeId"].as_str().unwrap_or("plan")}})
            }
            "session/prompt" => {
                let mut parts = Vec::new();
                if let Some(bs) = p["prompt"].as_array() {
                    parts.extend(bs.iter().filter_map(|b| b["text"].as_str()));
                }
                let prompt = parts.join("\n");
                let rec = InvocationRecord {
                    provider: "agy".into(),
                    model: model.clone(),
                    effort: effort.clone(),
                    account_env_key: rel_acct("agy", &ctx.cfg.sandbox_root),
                    instructions_text: Some(prompt.clone()),
                    prompt_text: prompt,
                    resume_token: resume.clone(),
                    sandbox_flags: flags.clone(),
                    readable_dirs: dirs.clone(),
                    mcp_targets: mcp.clone(),
                    ..InvocationRecord::default()
                };
                let (_, act, reply) = ctx.record(rec)?;
                if matches!(act, FakeAction::FailExit17 | FakeAction::Fail429RateLimit) {
                    let (exit, code, msg) = if act == FakeAction::FailExit17 {
                        (17, -32000, "simulated failure")
                    } else {
                        (1, 429, "429 rate limit exceeded")
                    };
                    rpc(&mut out, id, "error", json!({"code":code,"message":msg}))?;
                    return Ok(exit);
                }
                let sid = p["sessionId"].as_str().unwrap_or("agy-s-1");
                let upd = json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":sid,"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":reply}}}});
                writeln!(out, "{upd}").map_err(s)?;
                out.flush().map_err(s)?;
                json!({"stopReason":"end_turn"})
            }
            "session/close" => {
                rpc(&mut out, id, "result", json!({}))?;
                return Ok(0);
            }
            _ => continue,
        };
        rpc(&mut out, id, "result", res)?;
    }
    Ok(0)
}
