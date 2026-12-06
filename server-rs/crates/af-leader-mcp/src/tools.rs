use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use serde_json::{Map, Value, json};

use crate::config::{
    BridgeError, LeaderBridgeConfig, WORKER_DEFAULT_READ_LINES, WORKER_MAX_READ_LINES, err, map_err,
};
use crate::guards::{
    build_pr_merge_args, normalize_abs_path, validate_head_sha_40_hex, verify_linked_worktree_cwd,
    verify_worktree_create_paths, write_handover_file_safe,
};
use crate::process::{CommandOutput, run_command_bounded};
use crate::redact::{redact_json_value, redact_text};

type JsonMap = Map<String, Value>;

const GH_ENV: &[(&str, &str)] = &[
    ("GH_PROMPT_DISABLED", "1"),
    ("GIT_TERMINAL_PROMPT", "0"),
    ("NO_COLOR", "1"),
    ("CLICOLOR", "0"),
];
const VIEW_FIELDS: &str = "number,url,title,state,headRefOid,headRefName,baseRefName,mergeable,isDraft,author,body,additions,deletions,changedFiles";
const TOOLS_SCHEMA_JSON: &str = r#"{"tools":[
{"name":"bridge_worktree_create","description":"Create a linked git worktree strictly inside /tmp/af-*.","inputSchema":{"type":"object","properties":{"repo_path":{"type":"string"},"worktree_path":{"type":"string"},"branch":{"type":"string"},"base_ref":{"type":"string"}},"required":["repo_path","worktree_path","branch"],"additionalProperties":false},"annotations":{"readOnlyHint":false,"destructiveHint":false,"idempotentHint":false,"openWorldHint":false}},
{"name":"bridge_worker_start","description":"Start a herdr worker agent in a /tmp/af-* linked git worktree.","inputSchema":{"type":"object","properties":{"name":{"type":"string"},"kind":{"type":"string"},"cwd":{"type":"string"},"direction":{"type":"string","enum":["right","down"]},"source_pane":{"type":"string"},"prompt":{"type":"string"},"agent_args":{"type":"array","items":{"type":"string"}},"timeout_ms":{"type":"integer","minimum":1000,"maximum":300000}},"required":["name","kind","cwd"],"additionalProperties":false},"annotations":{"readOnlyHint":false,"destructiveHint":false,"idempotentHint":false,"openWorldHint":false}},
{"name":"bridge_worker_prompt","description":"Send a prompt to an authorized worker pane.","inputSchema":{"type":"object","properties":{"target":{"type":"string"},"prompt":{"type":"string"},"wait":{"type":"boolean"},"timeout_ms":{"type":"integer","minimum":1000,"maximum":300000}},"required":["target","prompt"],"additionalProperties":false},"annotations":{"readOnlyHint":false,"destructiveHint":false,"idempotentHint":false,"openWorldHint":false}},
{"name":"bridge_worker_read","description":"Read status and redacted output from an authorized worker pane.","inputSchema":{"type":"object","properties":{"target":{"type":"string"},"lines":{"type":"integer","minimum":1,"maximum":500},"source":{"type":"string","enum":["recent","recent-unwrapped","visible","detection"]}},"required":["target"],"additionalProperties":false},"annotations":{"readOnlyHint":true,"destructiveHint":false,"idempotentHint":true,"openWorldHint":false}},
{"name":"bridge_handover_write","description":"Write a redacted regular file inside /tmp/af-handover.","inputSchema":{"type":"object","properties":{"path":{"type":"string"},"content":{"type":"string"}},"required":["path","content"],"additionalProperties":false},"annotations":{"readOnlyHint":false,"destructiveHint":false,"idempotentHint":true,"openWorldHint":false}},
{"name":"bridge_pr_read","description":"Read PR metadata or diff non-interactively via gh with redaction.","inputSchema":{"type":"object","properties":{"pr":{"type":["string","integer"]},"repo":{"type":"string"},"repo_path":{"type":"string"},"mode":{"type":"string","enum":["view","diff"]},"max_bytes":{"type":"integer","minimum":1024,"maximum":65536}},"required":["pr"],"additionalProperties":false},"annotations":{"readOnlyHint":true,"destructiveHint":false,"idempotentHint":true,"openWorldHint":true}},
{"name":"bridge_pr_merge","description":"Merge an OPEN PR via gh only when headRefOid matches approved_head_sha.","inputSchema":{"type":"object","properties":{"pr":{"type":["string","integer"]},"approved_head_sha":{"type":"string"},"repo":{"type":"string"},"repo_path":{"type":"string"},"approval_ref":{"type":"string"}},"required":["pr","approved_head_sha"],"additionalProperties":false},"annotations":{"readOnlyHint":false,"destructiveHint":true,"idempotentHint":false,"openWorldHint":true}}
]}"#;

pub struct LeaderBridgeState {
    config: LeaderBridgeConfig,
    started_workers: Mutex<HashMap<String, (String, PathBuf)>>,
}

impl LeaderBridgeState {
    pub fn new(config: LeaderBridgeConfig) -> Self {
        Self {
            config,
            started_workers: Mutex::new(HashMap::new()),
        }
    }

    pub fn tool_definitions() -> Value {
        serde_json::from_str(TOOLS_SCHEMA_JSON).unwrap_or_else(|_| json!({ "tools": [] }))
    }

    pub fn call_tool(&self, name: &str, args: &Value) -> Result<Value, BridgeError> {
        let obj = args
            .as_object()
            .ok_or_else(|| BridgeError::new("invalid_arguments", "Object expected"))?;
        match name {
            "bridge_worktree_create" => self.worktree_create(obj),
            "bridge_worker_start" => self.worker_start(obj),
            "bridge_worker_prompt" => self.worker_prompt(obj),
            "bridge_worker_read" => self.worker_read(obj),
            "bridge_handover_write" => self.handover_write(obj),
            "bridge_pr_read" => self.pr_read(obj),
            "bridge_pr_merge" => self.pr_merge(obj),
            other => err("unknown_tool", format!("Unknown tool: {other}")),
        }
    }

    fn verify_cwd(&self, cwd: &str) -> Result<PathBuf, BridgeError> {
        let c = &self.config;
        verify_linked_worktree_cwd(&c.git_bin, cwd, &c.tmp_root, c.cmd_timeout)
    }

    fn herdr_ok(
        &self,
        args: &[&str],
        to_ms: Option<u64>,
        code: &'static str,
    ) -> Result<CommandOutput, BridgeError> {
        let c = &self.config;
        let to = to_ms.map_or(c.cmd_timeout, |ms| {
            c.cmd_timeout.max(Duration::from_millis(ms + 5_000))
        });
        let out = run_command_bounded(&c.herdr_bin, args, &[], None, to, c.max_output_bytes)?;
        if out.success {
            Ok(out)
        } else {
            err(code, out.stderr.trim())
        }
    }

    fn gh_ok(
        &self,
        args: &[&str],
        cwd: Option<&Path>,
        max_b: usize,
        merge: bool,
        code: &'static str,
    ) -> Result<CommandOutput, BridgeError> {
        let c = &self.config;
        let to = if merge {
            c.merge_timeout
        } else {
            c.cmd_timeout
        };
        let out = run_command_bounded(&c.gh_bin, args, GH_ENV, cwd, to, max_b)?;
        if out.success {
            Ok(out)
        } else {
            err(code, out.stderr.trim())
        }
    }

    fn worktree_create(&self, args: &JsonMap) -> Result<Value, BridgeError> {
        let c = &self.config;
        let branch = validate_token(req_str(args, "branch")?, "invalid_git_ref", true)?;
        let base_ref = opt_str(args, "base_ref")?
            .map(|r| validate_token(r, "invalid_git_ref", true))
            .transpose()?
            .unwrap_or_else(|| "HEAD".into());
        let (repo, wt, main_co) = verify_worktree_create_paths(
            &c.git_bin,
            req_str(args, "repo_path")?,
            req_str(args, "worktree_path")?,
            &c.tmp_root,
            c.cmd_timeout,
        )?;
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
            &branch,
            &ts,
            &base_ref,
        ];
        let out = run_command_bounded(
            &c.git_bin,
            &ga,
            &[("GIT_OPTIONAL_LOCKS", "0")],
            None,
            c.cmd_timeout,
            c.max_output_bytes,
        )?;
        if !out.success {
            return err("git_worktree_add_failed", out.stderr.trim());
        }
        let created = self.verify_cwd(&ts)?;
        Ok(redact_json_value(
            json!({ "worktree_path": created.to_string_lossy(), "branch": branch, "base_ref": base_ref, "repo_root": main_co.to_string_lossy() }),
        ))
    }

    fn worker_start(&self, args: &JsonMap) -> Result<Value, BridgeError> {
        let name = validate_ident(req_str(args, "name")?, false, "invalid_identifier")?;
        let kind = validate_ident(req_str(args, "kind")?, false, "invalid_identifier")?;
        let dir = match opt_str(args, "direction")? {
            Some("right") | None => "right",
            Some("down") => "down",
            Some(o) => return err("invalid_direction", o),
        };
        let src_pane = opt_str(args, "source_pane")?
            .map(|p| validate_ident(p, true, "invalid_target"))
            .transpose()?;
        let prompt = opt_str(args, "prompt")?;
        let to_ms = parse_timeout_ms(args);
        let agent_args = parse_string_array(args, "agent_args")?;
        let canon_cwd = self.verify_cwd(req_str(args, "cwd")?)?;
        let cwd_str = canon_cwd.to_string_lossy().into_owned();

        let mut split: Vec<&str> = vec!["pane", "split"];
        if let Some(ref p) = src_pane {
            split.extend(["--pane", p]);
        } else {
            split.push("--current");
        }
        split.extend(["--direction", dir, "--cwd", &cwd_str, "--no-focus"]);
        let split_out = self.herdr_ok(&split, None, "herdr_pane_split_failed")?;
        let sj = map_err(
            serde_json::from_str::<Value>(&split_out.stdout),
            "herdr_parse_error",
        )?;
        let pane_id = jstr(sj.pointer("/result/pane/pane_id"))
            .ok_or_else(|| BridgeError::new("herdr_parse_error", "Missing pane_id"))?
            .to_string();

        let to_s = to_ms.to_string();
        let mut start: Vec<&str> = vec![
            "agent",
            "start",
            &name,
            "--kind",
            &kind,
            "--pane",
            &pane_id,
            "--timeout",
            &to_s,
        ];
        if !agent_args.is_empty() {
            start.push("--");
            start.extend(agent_args.iter().map(String::as_str));
        }
        self.herdr_ok(&start, Some(to_ms), "herdr_agent_start_failed")?;

        {
            let mut g = map_err(self.started_workers.lock(), "state_lock_poisoned")?;
            g.insert(pane_id.clone(), (pane_id.clone(), canon_cwd.clone()));
            g.insert(name.clone(), (pane_id.clone(), canon_cwd));
        }

        let mut prompt_sent = false;
        if let Some(text) = prompt
            && !text.trim().is_empty()
        {
            self.herdr_ok(
                &["agent", "prompt", &pane_id, text],
                None,
                "herdr_initial_prompt_failed",
            )?;
            prompt_sent = true;
        }
        Ok(redact_json_value(
            json!({ "pane_id": pane_id, "worker_name": name, "kind": kind, "cwd": cwd_str, "prompt_sent": prompt_sent }),
        ))
    }

    fn authorize_worker(&self, raw_target: &str) -> Result<(String, String, String), BridgeError> {
        let c = &self.config;
        let target = validate_ident(raw_target, true, "invalid_target")?;
        let known = map_err(self.started_workers.lock(), "state_lock_poisoned")?
            .get(&target)
            .cloned();
        let get_out = run_command_bounded(
            &c.herdr_bin,
            &["agent", "get", &target],
            &[],
            None,
            c.cmd_timeout,
            c.max_output_bytes,
        )?;
        if !get_out.success {
            let Some((pane_id, canon_cwd)) = known else {
                return err("unauthorized_worker_pane", "Not an authorized worker");
            };
            let pane_out = run_command_bounded(
                &c.herdr_bin,
                &["pane", "get", &pane_id],
                &[],
                None,
                c.cmd_timeout,
                c.max_output_bytes,
            )?;
            if pane_out.success
                && let Ok(pj) = serde_json::from_str::<Value>(&pane_out.stdout)
                && let Some(cwd) = pj.pointer("/result/pane/cwd").and_then(Value::as_str)
            {
                self.verify_cwd(cwd)?;
            }
            return Ok((
                pane_id,
                canon_cwd.to_string_lossy().into_owned(),
                "unknown".into(),
            ));
        }
        let parsed = map_err(
            serde_json::from_str::<Value>(&get_out.stdout),
            "herdr_parse_error",
        )?;
        let agent = parsed
            .pointer("/result/agent")
            .and_then(Value::as_object)
            .ok_or_else(|| BridgeError::new("unauthorized_worker_pane", "No active agent"))?;
        let pane_id = jstr(agent.get("pane_id"))
            .ok_or_else(|| BridgeError::new("herdr_parse_error", "Missing pane_id"))?
            .to_string();
        let canon = self.verify_cwd(
            jstr(agent.get("cwd"))
                .ok_or_else(|| BridgeError::new("unauthorized_worker_pane", "Missing cwd"))?,
        )?;
        if let Some(fg) = jstr(agent.get("foreground_cwd")) {
            self.verify_cwd(fg)?;
        }
        let status = agent
            .get("agent_status")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_string();
        Ok((pane_id, canon.to_string_lossy().into_owned(), status))
    }

    fn worker_prompt(&self, args: &JsonMap) -> Result<Value, BridgeError> {
        let target = req_str(args, "target")?;
        let prompt = args
            .get("prompt")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| BridgeError::new("invalid_arguments", "Missing 'prompt'"))?;
        let wait = args.get("wait").and_then(Value::as_bool).unwrap_or(false);
        let to_ms = parse_timeout_ms(args);
        let (pane_id, cwd, _) = self.authorize_worker(target)?;
        let ts = to_ms.to_string();
        let mut cmd = vec!["agent", "prompt", &pane_id, prompt];
        if wait {
            cmd.extend(["--wait", "--timeout", &ts]);
        }
        let out = self.herdr_ok(&cmd, wait.then_some(to_ms), "herdr_agent_prompt_failed")?;
        Ok(redact_json_value(
            json!({ "target": target, "pane_id": pane_id, "cwd": cwd, "submitted": true, "output": redact_text(out.stdout.trim()) }),
        ))
    }

    fn worker_read(&self, args: &JsonMap) -> Result<Value, BridgeError> {
        let target = req_str(args, "target")?;
        let lines = args
            .get("lines")
            .and_then(Value::as_u64)
            .map_or(WORKER_DEFAULT_READ_LINES, |n| {
                n.clamp(1, WORKER_MAX_READ_LINES as u64) as usize
            });
        let source = match opt_str(args, "source")? {
            Some("recent") => "recent",
            Some("recent-unwrapped") | None => "recent-unwrapped",
            Some("visible") => "visible",
            Some("detection") => "detection",
            Some(o) => return err("invalid_read_source", o),
        };
        let (pane_id, cwd, status) = self.authorize_worker(target)?;
        let ls = lines.to_string();
        let out = self.herdr_ok(
            &[
                "agent", "read", &pane_id, "--source", source, "--lines", &ls, "--format", "text",
            ],
            None,
            "herdr_agent_read_failed",
        )?;
        Ok(redact_json_value(
            json!({ "target": target, "pane_id": pane_id, "cwd": cwd, "agent_status": status, "output": redact_text(&out.stdout), "truncated": out.stdout_truncated }),
        ))
    }

    fn handover_write(&self, args: &JsonMap) -> Result<Value, BridgeError> {
        let raw_path = req_str(args, "path")?;
        let content = args
            .get("content")
            .and_then(Value::as_str)
            .ok_or_else(|| BridgeError::new("invalid_arguments", "Missing 'content'"))?;
        let (path, bytes_written, redacted) =
            write_handover_file_safe(&self.config.handover_root, raw_path, content)?;
        Ok(redact_json_value(
            json!({ "path": path.to_string_lossy(), "bytes_written": bytes_written, "redacted": redacted }),
        ))
    }

    fn pr_read(&self, args: &JsonMap) -> Result<Value, BridgeError> {
        let (pr, repo, repo_dir) = parse_pr_scope(args)?;
        let mode = match opt_str(args, "mode")? {
            Some("view") | None => "view",
            Some("diff") => "diff",
            Some(o) => return err("invalid_pr_read_mode", o),
        };
        let max_b = args
            .get("max_bytes")
            .and_then(Value::as_u64)
            .map_or(self.config.max_output_bytes, |n| {
                n.clamp(1024, self.config.max_output_bytes as u64) as usize
            });
        let mut ga = vec!["pr", mode, &pr];
        if let Some(ref r) = repo {
            ga.extend(["--repo", r]);
        }
        if mode == "view" {
            ga.extend(["--json", VIEW_FIELDS]);
        }
        let out = self.gh_ok(&ga, repo_dir.as_deref(), max_b, false, "gh_pr_read_failed")?;
        if mode == "view" {
            let parsed = map_err(serde_json::from_str::<Value>(&out.stdout), "gh_parse_error")?;
            return Ok(redact_json_value(
                json!({ "mode": "view", "pr": parsed, "truncated": out.stdout_truncated }),
            ));
        }
        Ok(redact_json_value(
            json!({ "mode": "diff", "pr": pr, "diff": redact_text(&out.stdout), "truncated": out.stdout_truncated }),
        ))
    }

    fn pr_merge(&self, args: &JsonMap) -> Result<Value, BridgeError> {
        let max_b = self.config.max_output_bytes;
        let (pr, repo, repo_dir) = parse_pr_scope(args)?;
        let approved_sha = validate_head_sha_40_hex(req_str(args, "approved_head_sha")?)?;
        let approval_ref = opt_str(args, "approval_ref")?.map(redact_text);

        let mut va = vec!["pr", "view", &pr];
        if let Some(ref r) = repo {
            va.extend(["--repo", r]);
        }
        va.extend(["--json", "number,url,state,headRefOid"]);
        let view_out = self.gh_ok(&va, repo_dir.as_deref(), max_b, false, "gh_pr_view_failed")?;
        let pr_json = map_err(
            serde_json::from_str::<Value>(&view_out.stdout),
            "gh_parse_error",
        )?;
        let state = pr_json
            .get("state")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if state != "OPEN" {
            return err("pr_not_open", format!("PR state '{state}' != OPEN"));
        }
        let live_sha = pr_json
            .get("headRefOid")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if live_sha != approved_sha {
            return err(
                "head_sha_mismatch",
                format!("'{live_sha}' != '{approved_sha}'"),
            );
        }

        let merge_args = build_pr_merge_args(&pr, repo.as_deref(), &approved_sha)?;
        let merge_refs: Vec<&str> = merge_args.iter().map(String::as_str).collect();
        let merge_out = self.gh_ok(
            &merge_refs,
            repo_dir.as_deref(),
            max_b,
            true,
            "gh_pr_merge_failed",
        )?;
        Ok(redact_json_value(json!({
            "merged": true, "pr": pr, "url": pr_json.get("url").cloned().unwrap_or(Value::Null),
            "approved_head_sha": approved_sha, "approval_ref": approval_ref, "output": redact_text(merge_out.stdout.trim()),
        })))
    }
}

fn jstr(val: Option<&Value>) -> Option<&str> {
    val.and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn req_str<'a>(args: &'a JsonMap, key: &str) -> Result<&'a str, BridgeError> {
    jstr(args.get(key))
        .ok_or_else(|| BridgeError::new("invalid_arguments", format!("Missing '{key}'")))
}

fn opt_str<'a>(args: &'a JsonMap, key: &str) -> Result<Option<&'a str>, BridgeError> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok((!s.trim().is_empty()).then_some(s.trim())),
        Some(_) => err("invalid_arguments", format!("'{key}' must be string")),
    }
}

fn parse_timeout_ms(args: &JsonMap) -> u64 {
    args.get("timeout_ms")
        .and_then(Value::as_u64)
        .map_or(30_000, |n| n.clamp(1_000, 300_000))
}

fn parse_string_array(args: &JsonMap, key: &str) -> Result<Vec<String>, BridgeError> {
    let Some(val) = args.get(key).filter(|v| !v.is_null()) else {
        return Ok(Vec::new());
    };
    let arr = val
        .as_array()
        .ok_or_else(|| BridgeError::new("invalid_arguments", format!("'{key}' must be array")))?;
    arr.iter()
        .map(|v| {
            let s = v
                .as_str()
                .ok_or_else(|| BridgeError::new("invalid_arguments", "Strings expected"))?;
            if s.contains('\0') {
                err("invalid_arguments", "NUL in entry")
            } else {
                Ok(s.to_string())
            }
        })
        .collect()
}

fn validate_token(
    raw: &str,
    code: &'static str,
    reject_dotdot: bool,
) -> Result<String, BridgeError> {
    let t = raw.trim();
    if t.is_empty()
        || t.starts_with('-')
        || (reject_dotdot && t.contains(".."))
        || t.contains('\0')
        || t.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return err(code, format!("Invalid token: {t}"));
    }
    Ok(t.to_string())
}

fn validate_ident(
    raw: &str,
    allow_target: bool,
    code: &'static str,
) -> Result<String, BridgeError> {
    let t = raw.trim();
    let b = t.as_bytes();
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

fn parse_pr_scope(
    args: &JsonMap,
) -> Result<(String, Option<String>, Option<PathBuf>), BridgeError> {
    let pr = match args.get("pr") {
        Some(Value::Number(n)) if n.as_u64().is_some_and(|v| v > 0) => n.to_string(),
        Some(Value::String(s)) => validate_token(s, "invalid_pr", false)?,
        _ => return err("invalid_pr", "Invalid or missing 'pr'"),
    };
    let repo = match opt_str(args, "repo")? {
        None => None,
        Some(raw) => {
            let (o, n) = raw
                .split_once('/')
                .ok_or_else(|| BridgeError::new("invalid_repo", "Need owner/name"))?;
            let ok = |p: &str| {
                !p.is_empty()
                    && !p.starts_with('-')
                    && !p.contains("..")
                    && p.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
            };
            if !ok(o) || !ok(n) || n.contains('/') {
                return err("invalid_repo", "Invalid owner/name");
            }
            Some(raw.to_string())
        }
    };
    let repo_dir = match opt_str(args, "repo_path")? {
        None => None,
        Some(raw) => {
            let c = map_err(
                std::fs::canonicalize(normalize_abs_path(raw)?),
                "invalid_repo_path",
            )?;
            if !c.is_dir() {
                return err("invalid_repo_path", "repo_path not dir");
            }
            Some(c)
        }
    };
    Ok((pr, repo, repo_dir))
}
