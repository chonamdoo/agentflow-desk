use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;

use serde_json::{Map, Value, json};

use crate::config::{
    BridgeError, LeaderBridgeConfig, WORKER_DEFAULT_READ_LINES, WORKER_MAX_READ_LINES, err,
    map_err, miss,
};
use crate::guards::{
    build_pr_merge_args, normalize_abs_path, validate_head_sha_40_hex, verify_linked_worktree_cwd,
    verify_worktree_create_paths, write_handover_file_safe,
};
use crate::process::{CommandOutput, ToolEnvProfile, run_cmd_ok};
use crate::redact::{redact_json_value, redact_text};

type JsonMap = Map<String, Value>;

const VIEW_FIELDS: &str = "number,url,title,state,headRefOid,headRefName,baseRefName,mergeable,isDraft,author,body,additions,deletions,changedFiles";
const MAX_PR_VIEW_CAPTURE: usize = 512 * 1024;
const TOOLS_SCHEMA_JSON: &str = r#"{"tools":[
{"name":"bridge_worktree_create","description":"Create a linked git worktree strictly inside /tmp/af-*.","inputSchema":{"type":"object","properties":{"repo_path":{"type":"string"},"worktree_path":{"type":"string"},"branch":{"type":"string"},"base_ref":{"type":"string"}},"required":["repo_path","worktree_path","branch"],"additionalProperties":false},"annotations":{"readOnlyHint":false,"destructiveHint":false,"idempotentHint":false,"openWorldHint":false}},
{"name":"bridge_worker_start","description":"Start a herdr worker agent in a /tmp/af-* linked git worktree.","inputSchema":{"type":"object","properties":{"name":{"type":"string"},"kind":{"type":"string"},"cwd":{"type":"string"},"direction":{"type":"string","enum":["right","down"]},"source_pane":{"type":"string"},"prompt":{"type":"string"},"agent_args":{"type":"array","items":{"type":"string"}},"timeout_ms":{"type":"integer","minimum":1000,"maximum":300000}},"required":["name","kind","cwd"],"additionalProperties":false},"annotations":{"readOnlyHint":false,"destructiveHint":false,"idempotentHint":false,"openWorldHint":false}},
{"name":"bridge_worker_prompt","description":"Send a prompt to an authorized worker pane.","inputSchema":{"type":"object","properties":{"target":{"type":"string"},"prompt":{"type":"string"},"wait":{"type":"boolean"},"timeout_ms":{"type":"integer","minimum":1000,"maximum":300000}},"required":["target","prompt"],"additionalProperties":false},"annotations":{"readOnlyHint":false,"destructiveHint":false,"idempotentHint":false,"openWorldHint":false}},
{"name":"bridge_worker_read","description":"Read status and redacted output from an authorized worker pane.","inputSchema":{"type":"object","properties":{"target":{"type":"string"},"lines":{"type":"integer","minimum":1,"maximum":500},"source":{"type":"string","enum":["recent","recent-unwrapped","visible","detection"]}},"required":["target"],"additionalProperties":false},"annotations":{"readOnlyHint":true,"destructiveHint":false,"idempotentHint":true,"openWorldHint":false}},
{"name":"bridge_handover_write","description":"Write a redacted regular file inside /tmp/af-handover.","inputSchema":{"type":"object","properties":{"path":{"type":"string"},"content":{"type":"string"}},"required":["path","content"],"additionalProperties":false},"annotations":{"readOnlyHint":false,"destructiveHint":false,"idempotentHint":true,"openWorldHint":false}},
{"name":"bridge_pr_read","description":"Read PR metadata or diff non-interactively via gh with redaction.","inputSchema":{"type":"object","properties":{"pr":{"type":["string","integer"]},"repo":{"type":"string"},"repo_path":{"type":"string"},"mode":{"type":"string","enum":["view","diff"]},"max_bytes":{"type":"integer","minimum":1024,"maximum":65536}},"required":["pr"],"additionalProperties":false},"annotations":{"readOnlyHint":true,"destructiveHint":false,"idempotentHint":true,"openWorldHint":true}},
{"name":"bridge_pr_merge","description":"Merge an OPEN PR via gh only when headRefOid matches approved_head_sha.","inputSchema":{"type":"object","properties":{"pr":{"type":["string","integer"]},"approved_head_sha":{"type":"string"},"repo":{"type":"string"},"repo_path":{"type":"string"},"approval_ref":{"type":"string"}},"required":["pr","approved_head_sha"],"additionalProperties":false},"annotations":{"readOnlyHint":false,"destructiveHint":true,"idempotentHint":false,"openWorldHint":true}}
]}"#;

static TOOL_DEFINITIONS_VALUE: OnceLock<Value> = OnceLock::new();
static TOOL_DEFINITIONS_JSON: OnceLock<String> = OnceLock::new();

pub struct LeaderBridgeState {
    config: LeaderBridgeConfig,
}

impl LeaderBridgeState {
    pub fn new(config: LeaderBridgeConfig) -> Self {
        Self { config }
    }

    fn tool_definitions_ref() -> &'static Value {
        TOOL_DEFINITIONS_VALUE.get_or_init(|| {
            serde_json::from_str(TOOLS_SCHEMA_JSON).unwrap_or_else(|_| json!({ "tools": [] }))
        })
    }

    pub fn tool_definitions() -> Value {
        Self::tool_definitions_ref().clone()
    }

    pub(crate) fn tool_definitions_json() -> &'static str {
        TOOL_DEFINITIONS_JSON
            .get_or_init(|| {
                serde_json::to_string(Self::tool_definitions_ref())
                    .unwrap_or_else(|_| "{\"tools\":[]}".to_string())
            })
            .as_str()
    }

    pub fn call_tool(&self, name: &str, args: &Value) -> Result<Value, BridgeError> {
        let obj = miss(args.as_object(), "invalid_arguments", "Object expected")?;
        type H = fn(&LeaderBridgeState, &JsonMap) -> Result<Value, BridgeError>;
        let (allowed, f): (&str, H) = match name {
            "bridge_worktree_create" => (
                "repo_path worktree_path branch base_ref",
                Self::worktree_create,
            ),
            "bridge_worker_start" => (
                "name kind cwd direction source_pane prompt agent_args timeout_ms",
                Self::worker_start,
            ),
            "bridge_worker_prompt" => ("target prompt wait timeout_ms", Self::worker_prompt),
            "bridge_worker_read" => ("target lines source", Self::worker_read),
            "bridge_handover_write" => ("path content", Self::handover_write),
            "bridge_pr_read" => ("pr repo repo_path mode max_bytes", Self::pr_read),
            "bridge_pr_merge" => (
                "pr approved_head_sha repo repo_path approval_ref",
                Self::pr_merge,
            ),
            other => return err("unknown_tool", format!("Unknown tool: {other}")),
        };
        for k in obj.keys() {
            if !allowed.split(' ').any(|a| a == k) {
                return err("invalid_arguments", format!("Unknown '{k}'"));
            }
        }
        f(self, obj)
    }

    fn verify_cwd(&self, cwd: &str) -> Result<PathBuf, BridgeError> {
        let c = &self.config;
        verify_linked_worktree_cwd(&c.git_bin, cwd, &c.tmp_root, c.cmd_timeout)
    }

    fn herdr_to(
        &self,
        args: &[&str],
        to_ms: Option<u64>,
        code: &'static str,
    ) -> Result<CommandOutput, BridgeError> {
        let c = &self.config;
        let to = to_ms.map_or(c.cmd_timeout, |ms| {
            c.cmd_timeout.max(Duration::from_millis(ms + 5_000))
        });
        run_cmd_ok(
            &c.herdr_bin,
            args,
            ToolEnvProfile::Herdr,
            None,
            to,
            c.max_output_bytes,
            code,
        )
    }

    fn herdr_json(&self, args: &[&str], code: &'static str) -> Result<Value, BridgeError> {
        map_err(
            serde_json::from_str(&self.herdr_to(args, None, code)?.stdout),
            "herdr_parse_error",
        )
    }

    fn gh<'a>(
        &self,
        s: &'a PrScope,
        mut args: Vec<&'a str>,
        cap: usize,
        to: Duration,
        code: &'static str,
    ) -> Result<CommandOutput, BridgeError> {
        if let Some(ref r) = s.repo {
            args.extend(["--repo", r.as_str()]);
        }
        run_cmd_ok(
            &self.config.gh_bin,
            &args,
            ToolEnvProfile::Gh,
            s.dir.as_deref(),
            to,
            cap,
            code,
        )
    }

    fn gh_view(
        &self,
        s: &PrScope,
        flds: &str,
        cap: usize,
        code: &'static str,
    ) -> Result<(Value, bool), BridgeError> {
        let out = self.gh(
            s,
            vec!["pr", "view", &s.pr, "--json", flds],
            cap,
            self.config.cmd_timeout,
            code,
        )?;
        Ok((
            map_err(serde_json::from_str(&out.stdout), "gh_parse_error")?,
            out.stdout_truncated,
        ))
    }

    fn verify_pane(&self, obj: &JsonMap) -> Result<PathBuf, BridgeError> {
        let canon = self.verify_cwd(req_j(obj, "cwd", "unauthorized_worker_pane")?)?;
        if let Some(fg) = jstr(obj.get("foreground_cwd")) {
            self.verify_cwd(fg)?;
        }
        Ok(canon)
    }

    fn worktree_create(&self, args: &JsonMap) -> Result<Value, BridgeError> {
        let c = &self.config;
        let br = val_tok(req(args, "branch")?, "invalid_git_ref", true)?;
        let base = opt(args, "base_ref")?
            .map(|r| val_tok(r, "invalid_git_ref", true))
            .transpose()?
            .unwrap_or_else(|| "HEAD".into());
        let (rp, wp) = (req(args, "repo_path")?, req(args, "worktree_path")?);
        let (repo, wt, main_co) =
            verify_worktree_create_paths(&c.git_bin, rp, wp, &c.tmp_root, c.cmd_timeout)?;
        let (rs, ts) = (
            repo.to_string_lossy().into_owned(),
            wt.to_string_lossy().into_owned(),
        );
        let ga = [
            "-C",
            &rs,
            "-c",
            "core.fsmonitor=false",
            "-c",
            "core.hooksPath=/dev/null",
            "worktree",
            "add",
            "-b",
            &br,
            &ts,
            &base,
        ];
        run_cmd_ok(
            &c.git_bin,
            &ga,
            ToolEnvProfile::Git,
            None,
            c.cmd_timeout,
            c.max_output_bytes,
            "git_worktree_add_failed",
        )?;
        let created = self.verify_cwd(&ts)?;
        Ok(redact_json_value(
            json!({ "worktree_path": created.to_string_lossy(), "branch": br, "base_ref": base, "repo_root": main_co.to_string_lossy() }),
        ))
    }

    fn worker_start(&self, args: &JsonMap) -> Result<Value, BridgeError> {
        let name = val_id(req(args, "name")?, false, "invalid_identifier")?;
        let kind = val_id(req(args, "kind")?, false, "invalid_identifier")?;
        let dir = match opt(args, "direction")? {
            Some("right") | None => "right",
            Some("down") => "down",
            Some(o) => return err("invalid_direction", o),
        };
        let src = opt(args, "source_pane")?
            .map(|p| val_id(p, true, "invalid_target"))
            .transpose()?;
        let (prompt, agent_args) = (opt(args, "prompt")?, parse_agent_args(args)?);
        let to_ms = opt_u64(args, "timeout_ms")?.map_or(30_000, |n| n.clamp(1_000, 300_000));
        let cwd = self
            .verify_cwd(req(args, "cwd")?)?
            .to_string_lossy()
            .into_owned();

        let mut split = vec!["pane", "split"];
        if let Some(ref p) = src {
            split.extend(["--pane", p]);
        } else {
            split.push("--current");
        }
        split.extend(["--direction", dir, "--cwd", &cwd, "--no-focus"]);
        let sj = self.herdr_json(&split, "herdr_pane_split_failed")?;
        let pane = ptr_obj(&sj, "/result/pane", "herdr_parse_error")?;
        let pid = val_id(
            req_j(pane, "pane_id", "herdr_parse_error")?,
            true,
            "herdr_parse_error",
        )?;

        let to_s = to_ms.to_string();
        let mut start = vec![
            "agent",
            "start",
            &name,
            "--kind",
            &kind,
            "--pane",
            &pid,
            "--timeout",
            &to_s,
        ];
        if !agent_args.is_empty() {
            start.push("--");
            start.extend(agent_args.iter().map(String::as_str));
        }
        self.herdr_to(&start, Some(to_ms), "herdr_agent_start_failed")?;
        if let Some(text) = prompt {
            self.herdr_to(
                &["agent", "prompt", "--", &pid, text],
                None,
                "herdr_initial_prompt_failed",
            )?;
        }
        Ok(redact_json_value(
            json!({ "pane_id": pid, "worker_name": name, "kind": kind, "cwd": cwd, "prompt_sent": prompt.is_some() }),
        ))
    }

    fn authorize_worker(&self, raw_target: &str) -> Result<(String, String, String), BridgeError> {
        let target = val_id(raw_target, true, "invalid_target")?;
        let pj = self.herdr_json(&["agent", "get", &target], "unauthorized_worker_pane")?;
        let agent = ptr_obj(&pj, "/result/agent", "unauthorized_worker_pane")?;
        let raw_pid = req_j(agent, "pane_id", "herdr_parse_error")?;
        let pid = val_id(raw_pid, true, "herdr_parse_error")?;
        let canon = self.verify_pane(agent)?;
        let pane_j = self.herdr_json(&["pane", "get", &pid], "unauthorized_worker_pane")?;
        self.verify_pane(ptr_obj(
            &pane_j,
            "/result/pane",
            "unauthorized_worker_pane",
        )?)?;
        let st = agent
            .get("agent_status")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_string();
        Ok((pid, canon.to_string_lossy().into_owned(), st))
    }

    fn worker_prompt(&self, args: &JsonMap) -> Result<Value, BridgeError> {
        let (target, prompt) = (req(args, "target")?, req(args, "prompt")?);
        let wait = opt_bool(args, "wait")?.unwrap_or(false);
        let to_ms = opt_u64(args, "timeout_ms")?.map_or(30_000, |n| n.clamp(1_000, 300_000));
        let (pid, cwd, _) = self.authorize_worker(target)?;
        let ts = to_ms.to_string();
        let mut cmd = vec!["agent", "prompt"];
        if wait {
            cmd.extend(["--wait", "--timeout", &ts]);
        }
        cmd.extend(["--", &pid, prompt]);
        let out = self.herdr_to(&cmd, wait.then_some(to_ms), "herdr_agent_prompt_failed")?;
        let msg = redact_text(out.stdout.trim());
        Ok(redact_json_value(
            json!({ "target": target, "pane_id": pid, "cwd": cwd, "submitted": true, "output": msg }),
        ))
    }

    fn worker_read(&self, args: &JsonMap) -> Result<Value, BridgeError> {
        let target = req(args, "target")?;
        let n_or = opt_u64(args, "lines")?;
        let lines = n_or.map_or(WORKER_DEFAULT_READ_LINES, |n| {
            n.clamp(1, WORKER_MAX_READ_LINES as u64) as usize
        });
        let src = match opt(args, "source")? {
            Some("recent") => "recent",
            Some("recent-unwrapped") | None => "recent-unwrapped",
            Some("visible") => "visible",
            Some("detection") => "detection",
            Some(o) => return err("invalid_read_source", o),
        };
        let (pid, cwd, status) = self.authorize_worker(target)?;
        let ls = lines.to_string();
        let ga = [
            "agent", "read", &pid, "--source", src, "--lines", &ls, "--format", "text",
        ];
        let out = self.herdr_to(&ga, None, "herdr_agent_read_failed")?;
        let text = redact_text(&out.stdout);
        Ok(redact_json_value(
            json!({ "target": target, "pane_id": pid, "cwd": cwd, "agent_status": status, "output": text, "truncated": out.stdout_truncated }),
        ))
    }

    fn handover_write(&self, args: &JsonMap) -> Result<Value, BridgeError> {
        let content = miss(
            args.get("content").and_then(Value::as_str),
            "invalid_arguments",
            "No content",
        )?;
        let (path, bw, red) =
            write_handover_file_safe(&self.config.handover_root, req(args, "path")?, content)?;
        Ok(redact_json_value(
            json!({ "path": path.to_string_lossy(), "bytes_written": bw, "redacted": red }),
        ))
    }

    fn pr_read(&self, args: &JsonMap) -> Result<Value, BridgeError> {
        let s = parse_pr_scope(args)?;
        let is_diff = match opt(args, "mode")? {
            Some("view") | None => false,
            Some("diff") => true,
            Some(o) => return err("invalid_pr_read_mode", o),
        };
        let cap = self.config.max_output_bytes;
        let max_b = opt_u64(args, "max_bytes")?.map_or(cap, |n| n.clamp(1024, cap as u64) as usize);
        if !is_diff {
            let (raw, pre_t) =
                self.gh_view(&s, VIEW_FIELDS, MAX_PR_VIEW_CAPTURE, "gh_pr_read_failed")?;
            let (mut red, mut trunc) = (redact_json_value(raw), pre_t);
            if serde_json::to_string(&red).map_or(0, |st| st.len()) > max_b {
                trunc = true;
                truncate_pr_view_body(&mut red, max_b);
            }
            return Ok(json!({ "mode": "view", "pr": red, "truncated": trunc }));
        }
        let out = self.gh(
            &s,
            vec!["pr", "diff", &s.pr],
            max_b,
            self.config.cmd_timeout,
            "gh_pr_read_failed",
        )?;
        Ok(redact_json_value(
            json!({ "mode": "diff", "pr": s.pr, "diff": redact_text(&out.stdout), "truncated": out.stdout_truncated }),
        ))
    }

    fn pr_merge(&self, args: &JsonMap) -> Result<Value, BridgeError> {
        let c = &self.config;
        let s = parse_pr_scope(args)?;
        let sha = validate_head_sha_40_hex(req(args, "approved_head_sha")?)?;
        let approval_ref = opt(args, "approval_ref")?.map(redact_text);
        let (pj, _) = self.gh_view(
            &s,
            "number,url,state,headRefOid",
            c.max_output_bytes,
            "gh_pr_view_failed",
        )?;
        let state = pj.get("state").and_then(Value::as_str).unwrap_or_default();
        if state != "OPEN" {
            return err("pr_not_open", format!("PR state '{state}' != OPEN"));
        }
        let live = pj
            .get("headRefOid")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if live != sha {
            return err("head_sha_mismatch", format!("'{live}' != '{sha}'"));
        }
        let num = pj.get("number").and_then(Value::as_u64).filter(|&n| n > 0);
        let n = miss(num, "gh_parse_error", "No PR#")?.to_string();
        let ma = build_pr_merge_args(&n, s.repo.as_deref(), &sha)?;
        let mr: Vec<&str> = ma.iter().map(String::as_str).collect();
        let mout = run_cmd_ok(
            &c.gh_bin,
            &mr,
            ToolEnvProfile::Gh,
            s.dir.as_deref(),
            c.merge_timeout,
            c.max_output_bytes,
            "gh_pr_merge_failed",
        )?;
        let url = pj.get("url").cloned().unwrap_or(Value::Null);
        let out = redact_text(mout.stdout.trim());
        Ok(redact_json_value(
            json!({ "merged": true, "pr": n, "url": url, "approved_head_sha": sha, "approval_ref": approval_ref, "output": out }),
        ))
    }
}

struct PrScope {
    pr: String,
    repo: Option<String>,
    dir: Option<PathBuf>,
}
fn ptr_obj<'a>(v: &'a Value, p: &str, c: &'static str) -> Result<&'a JsonMap, BridgeError> {
    miss(v.pointer(p).and_then(Value::as_object), c, p)
}
fn req_j<'a>(o: &'a JsonMap, k: &str, c: &'static str) -> Result<&'a str, BridgeError> {
    miss(jstr(o.get(k)), c, k)
}
fn jstr(val: Option<&Value>) -> Option<&str> {
    val.and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}
fn req<'a>(args: &'a JsonMap, k: &str) -> Result<&'a str, BridgeError> {
    req_j(args, k, "invalid_arguments")
}
fn opt<'a>(args: &'a JsonMap, k: &str) -> Result<Option<&'a str>, BridgeError> {
    match args.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok((!s.trim().is_empty()).then_some(s.trim())),
        Some(_) => err("invalid_arguments", format!("'{k}' must be str")),
    }
}
fn opt_u64(args: &JsonMap, k: &str) -> Result<Option<u64>, BridgeError> {
    match args.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => miss(v.as_u64(), "invalid_arguments", k).map(Some),
    }
}
fn opt_bool(args: &JsonMap, k: &str) -> Result<Option<bool>, BridgeError> {
    match args.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => miss(v.as_bool(), "invalid_arguments", k).map(Some),
    }
}
fn parse_agent_args(args: &JsonMap) -> Result<Vec<String>, BridgeError> {
    let Some(val) = args.get("agent_args").filter(|v| !v.is_null()) else {
        return Ok(Vec::new());
    };
    let arr = miss(val.as_array(), "invalid_arguments", "agent_args array")?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let s = miss(item.as_str(), "invalid_arguments", "agent_args str")?;
        if s.contains('\0') {
            return err("invalid_arguments", "NUL in agent_args");
        }
        let t = s.trim();
        let low = t.to_ascii_lowercase();
        let flag = low.split('=').next().unwrap_or("");
        if t.starts_with("-C")
            || matches!(
                flag,
                "--cd" | "--add-dir" | "--cwd" | "--dir" | "--worktree" | "-w"
            )
        {
            return err("forbidden_agent_arg", format!("Forbidden arg: {t}"));
        }
        out.push(s.to_string());
    }
    Ok(out)
}
fn val_tok(raw: &str, code: &'static str, dotdot: bool) -> Result<String, BridgeError> {
    let t = raw.trim();
    if t.is_empty()
        || t.starts_with('-')
        || (dotdot && t.contains(".."))
        || t.contains('\0')
        || t.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return err(code, format!("Invalid token: {t}"));
    }
    Ok(t.to_string())
}
fn val_id(raw: &str, allow_target: bool, code: &'static str) -> Result<String, BridgeError> {
    let (t, b) = (raw.trim(), raw.trim().as_bytes());
    let ok = if allow_target {
        !t.is_empty()
            && !t.starts_with('-')
            && t.len() <= 64
            && t.bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b':' | b'_' | b'-'))
    } else {
        !b.is_empty()
            && b.len() <= 32
            && b[0].is_ascii_lowercase()
            && b[1..]
                .iter()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'_' | b'-'))
    };
    if ok {
        Ok(t.to_string())
    } else {
        err(code, format!("Invalid ident: {t}"))
    }
}
fn valid_slug_part(p: &str) -> bool {
    !p.is_empty()
        && !p.starts_with('-')
        && !p.contains("..")
        && p.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}
fn parse_pr_scope(args: &JsonMap) -> Result<PrScope, BridgeError> {
    let pr = match args.get("pr") {
        Some(Value::Number(n)) if n.as_u64().is_some_and(|v| v > 0) => n.to_string(),
        Some(Value::String(s)) => val_tok(s, "invalid_pr", false)?,
        _ => return err("invalid_pr", "Invalid 'pr'"),
    };
    let mut repo = None;
    if let Some(raw) = opt(args, "repo")? {
        let (o, n) = miss(raw.split_once('/'), "invalid_repo", "Need owner/name")?;
        if !valid_slug_part(o) || !valid_slug_part(n) || n.contains('/') {
            return err("invalid_repo", "Invalid owner/name");
        }
        repo = Some(raw.to_string());
    }
    let mut dir = None;
    if let Some(raw) = opt(args, "repo_path")? {
        let p = normalize_abs_path(raw)?;
        let c = map_err(std::fs::canonicalize(p), "invalid_repo_path")?;
        if !c.is_dir() {
            return err("invalid_repo_path", "repo_path not dir");
        }
        dir = Some(c);
    }
    Ok(PrScope { pr, repo, dir })
}

fn truncate_utf8_bytes(raw: &str, max_bytes: usize) -> &str {
    if raw.len() <= max_bytes {
        return raw;
    }
    let mut end = max_bytes;
    while end > 0 && !raw.is_char_boundary(end) {
        end -= 1;
    }
    &raw[..end]
}

fn truncate_pr_view_body(pr_val: &mut Value, max_b: usize) {
    let Some(obj) = pr_val.as_object_mut() else {
        return;
    };
    let original_body = obj
        .get("body")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    obj.insert("body".into(), Value::String(String::new()));
    let overhead = serde_json::to_string(obj).map_or(max_b, |s| s.len());
    let mut limit = (max_b / 2).min(max_b.saturating_sub(overhead));
    loop {
        let sliced = truncate_utf8_bytes(&original_body, limit);
        obj.insert("body".into(), Value::String(sliced.to_string()));
        if limit == 0 || serde_json::to_string(obj).map_or(0, |s| s.len()) <= max_b {
            break;
        }
        limit /= 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_utf8_bytes_preserves_multibyte_char_boundaries() {
        assert_eq!(truncate_utf8_bytes("hello", 10), "hello");
        assert_eq!(truncate_utf8_bytes("hello", 3), "hel");
        let text = "a🦀한b";
        assert_eq!(truncate_utf8_bytes(text, 0), "");
        assert_eq!(truncate_utf8_bytes(text, 1), "a");
        assert_eq!(truncate_utf8_bytes(text, 4), "a");
        assert_eq!(truncate_utf8_bytes(text, 5), "a🦀");
        assert_eq!(truncate_utf8_bytes(text, 7), "a🦀");
        assert_eq!(truncate_utf8_bytes(text, 8), "a🦀한");
        assert_eq!(truncate_utf8_bytes(text, 9), "a🦀한b");
    }

    #[test]
    fn truncate_pr_view_body_caps_multibyte_body_within_byte_budget() {
        let max_b = 1024;
        let multibyte_body = "🦀한".repeat(400);
        assert!(multibyte_body.len() > max_b);
        let mut pr = json!({
            "number": 42,
            "url": "https://example.invalid/org/repo/pull/42",
            "title": "UTF-8 truncation test",
            "state": "OPEN",
            "body": multibyte_body,
        });

        truncate_pr_view_body(&mut pr, max_b);

        let body = pr["body"].as_str().expect("body string");
        assert!(std::str::from_utf8(body.as_bytes()).is_ok());
        assert!(body.len() <= max_b / 2);
        assert!(body.len() <= max_b);
        assert!(body.ends_with('🦀') || body.ends_with('한'));
        let serialized = serde_json::to_string(&pr).expect("serialize pr");
        assert!(serialized.len() <= max_b);

        let mut quote_heavy = json!({
            "number": 43,
            "title": "Escape heavy body",
            "body": "\"".repeat(800),
        });
        truncate_pr_view_body(&mut quote_heavy, max_b);
        let qbody = quote_heavy["body"].as_str().expect("quote body");
        assert!(qbody.len() <= max_b / 2);
        assert!(serde_json::to_string(&quote_heavy).unwrap().len() <= max_b);
    }
}
