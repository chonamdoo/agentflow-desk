use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Map, Value, json};

pub const ACP_PROTOCOL_VERSION: u64 = 1;
pub const CLIENT_NAME: &str = "agentflow";
pub const CLIENT_TITLE: &str = "AgentFlow";
pub const DISABLE_AUTO_UPDATE_KEY: &str = "AGY_CLI_DISABLE_AUTO_UPDATE";
pub const DISABLE_AUTO_UPDATE_VAL: &str = "true";
pub const HOME_ISOLATION: &str = "unsupported";
pub const CORE_TOOLS: [&str; 4] = ["run_command", "read_file", "write_file", "edit_file"];

pub const KNOWN_ACP_TOOLS: [&str; 16] = [
    "run_command",
    "read_file",
    "write_file",
    "edit_file",
    "view_file",
    "list_dir",
    "find_by_name",
    "grep_search",
    "write_to_file",
    "replace_file_content",
    "multi_replace_file_content",
    "delete_file",
    "ask_question",
    "schedule",
    "manage_task",
    "invoke_subagent",
];

pub const FORBIDDEN_FLAGS: [&str; 12] = [
    "--dangerously-skip-permissions",
    "--remote-agent",
    "--remote-control",
    "--process-per-session",
    "--json-schema",
    "--fallback-model",
    "--model-fallback",
    "--add-dir",
    "--safe-mode",
    "--bare",
    "--ephemeral",
    "--disable-tools",
];

pub const STRIPPED_ENV_KEYS: [&str; 4] = [
    "CLAUDECODE",
    "CODEX_THREAD_ID",
    "AF_HOST_SESSION",
    "DBUS_SESSION_BUS_ADDRESS",
];

const ALLOWLIST_ENV_KEYS: [&str; 3] = ["USER", "LANG", "TMPDIR"];
const PASSTHROUGH_EXACT_KEYS: [&str; 3] = ["AGY_HOME", "GEMINI_API_KEY", "AGY_ADC_AUTH"];
const PASSTHROUGH_PREFIX: &str = "GOOGLE_CLOUD_";

pub fn ensure_spawn_enabled() -> Result<(), &'static str> {
    if crate::agy::AGY_SPAWN_ENABLED {
        Ok(())
    } else {
        Err("agy ACP worker spawn is disabled (AGY_SPAWN_ENABLED=false)")
    }
}

pub fn default_acp_argv(binary: &Path) -> Result<Vec<String>, &'static str> {
    if !binary.is_absolute() {
        return Err("agy binary path must be absolute");
    }
    let bin = binary
        .to_str()
        .ok_or("agy binary path must be valid UTF-8")?
        .to_owned();
    let argv = vec![bin, "acp".to_owned()];
    validate_acp_argv(&argv)?;
    Ok(argv)
}

pub fn validate_acp_argv(argv: &[String]) -> Result<(), &'static str> {
    let Some(program) = argv.first() else {
        return Err("empty agy ACP argv");
    };
    if !Path::new(program).is_absolute() {
        return Err("agy ACP binary must be an absolute path");
    }
    if argv.get(1).map(String::as_str) != Some("acp") {
        return Err("agy ACP argv must invoke the `acp` subcommand");
    }
    if af_core::secret::argv_secret(argv).is_some() {
        return Err("secret_shaped argument rejected in agy ACP argv");
    }
    for (idx, arg) in argv.iter().enumerate().skip(2) {
        let flag = arg.split('=').next().unwrap_or(arg);
        if FORBIDDEN_FLAGS.contains(&flag) {
            return Err("forbidden flag in agy ACP argv");
        }
        if flag.contains("fallback") && flag.starts_with('-') {
            return Err("model fallback flag is forbidden in agy ACP argv");
        }
        if flag == "--disabled-tools" || flag == "--disallowed-tools" {
            let value = arg
                .split_once('=')
                .map(|(_, v)| v)
                .or_else(|| argv.get(idx + 1).map(String::as_str))
                .unwrap_or("");
            if value.is_empty() || CORE_TOOLS.iter().any(|t| value.contains(t)) {
                return Err("core tools must never be disabled in agy ACP argv");
            }
        }
    }
    Ok(())
}

pub fn build_acp_env(
    path_env: &str,
    caller_home: &Path,
    caller_env: &[(String, String)],
) -> Result<Vec<(String, String)>, &'static str> {
    if !caller_home.is_absolute() {
        return Err("caller HOME must be absolute");
    }
    let home = caller_home
        .to_str()
        .ok_or("caller HOME must be valid UTF-8")?
        .to_owned();
    let mut env = BTreeMap::new();
    for (key, value) in caller_env {
        let allowed = ALLOWLIST_ENV_KEYS.contains(&key.as_str())
            || PASSTHROUGH_EXACT_KEYS.contains(&key.as_str())
            || key.starts_with(PASSTHROUGH_PREFIX);
        if allowed && !STRIPPED_ENV_KEYS.contains(&key.as_str()) {
            env.insert(key.clone(), value.clone());
        }
    }
    env.insert("HOME".to_owned(), home);
    env.insert("PATH".to_owned(), path_env.to_owned());
    env.insert(
        DISABLE_AUTO_UPDATE_KEY.to_owned(),
        DISABLE_AUTO_UPDATE_VAL.to_owned(),
    );
    for stripped in STRIPPED_ENV_KEYS {
        env.remove(stripped);
    }
    Ok(env.into_iter().collect())
}

pub fn initialize_request(id: u64, kit_version: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "initialize",
        "params": {
            "protocolVersion": ACP_PROTOCOL_VERSION,
            "clientCapabilities": {
                "fs": {
                    "readTextFile": false,
                    "writeTextFile": false
                },
                "terminal": false
            },
            "clientInfo": {
                "name": CLIENT_NAME,
                "title": CLIENT_TITLE,
                "version": kit_version
            }
        }
    })
}

pub fn session_new_request(id: u64, cwd: &Path) -> Result<Value, &'static str> {
    if !cwd.is_absolute() {
        return Err("ACP session cwd must be absolute");
    }
    let cwd_text = cwd.to_str().ok_or("ACP session cwd must be valid UTF-8")?;
    Ok(json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "session/new",
        "params": {
            "cwd": cwd_text,
            "mcpServers": []
        }
    }))
}

pub fn session_prompt_request(id: u64, session_id: &str, render_text: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "session/prompt",
        "params": {
            "sessionId": session_id,
            "prompt": [
                {
                    "type": "text",
                    "text": render_text
                }
            ]
        }
    })
}

pub fn session_cancel_notification(session_id: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "method": "session/cancel",
        "params": {
            "sessionId": session_id
        }
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PermissionOption {
    pub option_id: String,
    pub kind: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PermissionRequest {
    pub session_id: Option<String>,
    pub tool_name: String,
    pub args: Option<Map<String, Value>>,
    pub options: Vec<PermissionOption>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PermissionDecision {
    AllowOnce {
        option_id: String,
    },
    RejectOnce {
        option_id: String,
        reason: &'static str,
    },
    Cancelled {
        reason: &'static str,
    },
    TurnEnd,
}

pub fn parse_permission_request(params: &Value) -> Option<PermissionRequest> {
    let obj = params.as_object()?;
    let session_id = obj
        .get("sessionId")
        .and_then(Value::as_str)
        .map(ToOwned::to_owned);
    let tool_call = obj
        .get("toolCall")
        .or_else(|| obj.get("tool_call"))
        .and_then(Value::as_object);
    let tool_name = tool_call
        .and_then(|tc| tc.get("name").and_then(Value::as_str))
        .or_else(|| obj.get("toolName").and_then(Value::as_str))
        .unwrap_or("")
        .to_owned();
    let args = tool_call
        .and_then(|tc| {
            tc.get("rawInput")
                .or_else(|| tc.get("args"))
                .or_else(|| tc.get("input"))
        })
        .and_then(Value::as_object)
        .cloned();
    let options = obj
        .get("options")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|item| {
                    let m = item.as_object()?;
                    let option_id = m
                        .get("optionId")
                        .or_else(|| m.get("option_id"))
                        .and_then(Value::as_str)?
                        .to_owned();
                    let kind = m.get("kind").and_then(Value::as_str)?.to_owned();
                    Some(PermissionOption { option_id, kind })
                })
                .collect()
        })
        .unwrap_or_default();
    Some(PermissionRequest {
        session_id,
        tool_name,
        args,
        options,
    })
}

pub fn fixed_tool_rejection(tool_name: &str, args: &Map<String, Value>) -> Option<&'static str> {
    match tool_name {
        "schedule" => Some("launcher_reject_schedule"),
        "manage_task" => Some("launcher_reject_manage_task"),
        "run_command" => {
            let bypass_denied = ["BypassSandbox", "bypassSandbox"].into_iter().any(|key| {
                args.get(key)
                    .is_some_and(|v| !matches!(v, Value::Bool(false) | Value::Null))
            });
            bypass_denied.then_some("launcher_reject_bypass_sandbox")
        }
        "invoke_subagent" => {
            for key in ["Subagents", "subagents"] {
                let Some(subagents_val) = args.get(key) else {
                    continue;
                };
                if subagents_val.is_null() {
                    continue;
                }
                let Some(items) = subagents_val.as_array() else {
                    return Some("launcher_reject_subagent_workspace");
                };
                let has_workspace_or_malformed = items.iter().any(|item| {
                    let Some(m) = item.as_object() else {
                        return true;
                    };
                    ["Workspace", "workspace"]
                        .into_iter()
                        .any(|wkey| m.get(wkey).is_some_and(|v| !v.is_null()))
                });
                if has_workspace_or_malformed {
                    return Some("launcher_reject_subagent_workspace");
                }
            }
            None
        }
        _ => None,
    }
}

pub fn evaluate_permission<F>(req: &PermissionRequest, boundary_blocks: F) -> PermissionDecision
where
    F: FnOnce(&str, &Map<String, Value>) -> bool,
{
    if req.tool_name == "ask_question" {
        return PermissionDecision::TurnEnd;
    }
    let reject_option = req
        .options
        .iter()
        .find(|o| o.kind == "reject_once")
        .map(|o| o.option_id.clone());
    let deny = |reason: &'static str| match reject_option {
        Some(option_id) => PermissionDecision::RejectOnce { option_id, reason },
        None => PermissionDecision::Cancelled { reason },
    };
    if req.tool_name.is_empty() || !KNOWN_ACP_TOOLS.contains(&req.tool_name.as_str()) {
        return deny("unknown_acp_tool");
    }
    if matches!(req.tool_name.as_str(), "schedule" | "manage_task") {
        let empty = Map::new();
        let reason = fixed_tool_rejection(&req.tool_name, &empty).unwrap_or("launcher_reject");
        return deny(reason);
    }
    let Some(args) = req.args.as_ref() else {
        return deny("missing_or_invalid_tool_args");
    };
    if let Some(reason) = fixed_tool_rejection(&req.tool_name, args) {
        return deny(reason);
    }
    if boundary_blocks(&req.tool_name, args) {
        return deny("boundary_rule_blocked");
    }
    match req.options.iter().find(|o| o.kind == "allow_once") {
        Some(opt) => PermissionDecision::AllowOnce {
            option_id: opt.option_id.clone(),
        },
        None => deny("allow_once_unavailable"),
    }
}

pub fn permission_response(id: &Value, decision: &PermissionDecision) -> Value {
    match decision {
        PermissionDecision::AllowOnce { option_id }
        | PermissionDecision::RejectOnce { option_id, .. } => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "outcome": {
                    "outcome": "selected",
                    "optionId": option_id
                }
            }
        }),
        PermissionDecision::Cancelled { .. } | PermissionDecision::TurnEnd => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "outcome": {
                    "outcome": "cancelled"
                }
            }
        }),
    }
}

pub fn is_auth_or_trust_method(method: &str) -> bool {
    matches!(
        method,
        "authenticate"
            | "session/authenticate"
            | "workspace/trust"
            | "session/trust"
            | "auth/login"
    )
}

pub fn is_unsupported_client_method(method: &str) -> bool {
    method != "session/request_permission"
}

pub fn method_refused_response(id: &Value, reason: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": -32601,
            "message": reason
        }
    })
}

pub fn extract_update_session_id(params: &Value) -> Option<&str> {
    params.as_object()?.get("sessionId").and_then(Value::as_str)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamCommandEvidence {
    pub command: String,
    pub exit_code: Option<i64>,
    pub source: &'static str,
    pub exit_source: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToolCallMapping {
    Recorded(StreamCommandEvidence),
    DroppedSecret,
    NotCommand,
}

pub fn map_tool_call_update(params: &Value) -> ToolCallMapping {
    let Some(obj) = params.as_object() else {
        return ToolCallMapping::NotCommand;
    };
    let update = obj.get("update").and_then(Value::as_object).unwrap_or(obj);
    let kind = update
        .get("sessionUpdate")
        .or_else(|| update.get("type"))
        .and_then(Value::as_str)
        .unwrap_or("");
    if kind != "tool_call" && kind != "tool_call_update" {
        return ToolCallMapping::NotCommand;
    }
    let name = update
        .get("name")
        .or_else(|| update.get("toolName"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let raw_input = update
        .get("rawInput")
        .or_else(|| update.get("args"))
        .and_then(Value::as_object);
    let command = raw_input
        .and_then(|m| {
            m.get("CommandLine")
                .or_else(|| m.get("command"))
                .and_then(Value::as_str)
        })
        .unwrap_or("");
    if name != "run_command" && command.is_empty() {
        return ToolCallMapping::NotCommand;
    }
    if command.is_empty() {
        return ToolCallMapping::NotCommand;
    }
    if af_core::secret::secret_shaped(command).is_some() {
        return ToolCallMapping::DroppedSecret;
    }
    let output_text = update
        .get("rawOutput")
        .or_else(|| update.get("output"))
        .map(|v| match v {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        })
        .unwrap_or_default();
    if !output_text.is_empty() && af_core::secret::secret_shaped(&output_text).is_some() {
        return ToolCallMapping::DroppedSecret;
    }
    let raw_obj = update.get("rawOutput").and_then(Value::as_object);
    let mut exit_code: Option<i64> = None;
    let mut conflict = false;
    for candidate in [
        update.get("exitCode"),
        update.get("exit_code"),
        raw_obj.and_then(|m| m.get("exitCode")),
        raw_obj.and_then(|m| m.get("exit_code")),
    ]
    .into_iter()
    .flatten()
    {
        match candidate.as_i64() {
            Some(code) => match exit_code {
                None => exit_code = Some(code),
                Some(prev) if prev == code => {}
                Some(_) => conflict = true,
            },
            None => conflict = true,
        }
    }
    if conflict {
        exit_code = None;
    }
    ToolCallMapping::Recorded(StreamCommandEvidence {
        command: command.to_owned(),
        exit_code,
        source: "host_stream",
        exit_source: "stream",
    })
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AcpUsage {
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub thought_tokens_unmapped: Option<u64>,
    pub cached_read_tokens: Option<u64>,
    pub cached_write_tokens_unmapped: Option<u64>,
    pub model_observed: Option<String>,
    pub usd: Option<f64>,
}

pub fn parse_prompt_usage(result: &Value) -> AcpUsage {
    let Some(obj) = result.as_object() else {
        return AcpUsage::default();
    };
    let model_observed = obj
        .get("model")
        .or_else(|| obj.get("modelObserved"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned);
    let Some(u) = obj.get("usage").and_then(Value::as_object) else {
        return AcpUsage {
            model_observed,
            ..AcpUsage::default()
        };
    };
    AcpUsage {
        input_tokens: u.get("inputTokens").and_then(Value::as_u64),
        output_tokens: u.get("outputTokens").and_then(Value::as_u64),
        thought_tokens_unmapped: u.get("thoughtTokens").and_then(Value::as_u64),
        cached_read_tokens: u.get("cachedReadTokens").and_then(Value::as_u64),
        cached_write_tokens_unmapped: u.get("cachedWriteTokens").and_then(Value::as_u64),
        model_observed,
        usd: None,
    }
}

pub fn extract_session_id(result: &Value) -> Option<String> {
    result
        .as_object()?
        .get("sessionId")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn standard_options() -> Vec<PermissionOption> {
        vec![
            PermissionOption {
                option_id: "always".into(),
                kind: "allow_always".into(),
            },
            PermissionOption {
                option_id: "once".into(),
                kind: "allow_once".into(),
            },
            PermissionOption {
                option_id: "reject".into(),
                kind: "reject_once".into(),
            },
        ]
    }

    #[test]
    fn spawn_gate_is_false_by_default() {
        assert!(ensure_spawn_enabled().is_err());
    }

    #[test]
    fn initialize_and_session_new_fix_acp_contract() {
        let init = initialize_request(1, "2.0.0-alpha.2");
        assert_eq!(init["params"]["protocolVersion"], 1);
        assert_eq!(
            init["params"]["clientCapabilities"],
            json!({"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false})
        );
        assert!(
            init["params"]["clientCapabilities"]
                .get("elicitation")
                .is_none()
        );
        assert_eq!(
            init["params"]["clientInfo"],
            json!({"name": "agentflow", "title": "AgentFlow", "version": "2.0.0-alpha.2"})
        );
        let new_sess = session_new_request(2, Path::new("/tmp/ws")).unwrap();
        assert_eq!(new_sess["params"]["mcpServers"], json!([]));
        assert!(new_sess["params"].get("_meta").is_none());
        assert!(session_new_request(2, Path::new("relative/ws")).is_err());
    }

    #[test]
    fn argv_validation_rejects_forbidden_flags_and_core_tool_disabling() {
        assert!(default_acp_argv(Path::new("/usr/local/bin/agy")).is_ok());
        assert!(default_acp_argv(Path::new("agy")).is_err());
        assert!(validate_acp_argv(&["/usr/bin/agy".into(), "-p".into()]).is_err());
        for flag in FORBIDDEN_FLAGS {
            let argv = vec!["/usr/bin/agy".into(), "acp".into(), flag.into()];
            assert!(validate_acp_argv(&argv).is_err(), "{flag}");
        }
        for tool in CORE_TOOLS {
            let argv = vec![
                "/usr/bin/agy".into(),
                "acp".into(),
                format!("--disabled-tools={tool}"),
            ];
            assert!(validate_acp_argv(&argv).is_err(), "{tool}");
        }
    }

    #[test]
    fn env_builder_strips_parent_markers_and_dbus_and_sets_auto_update_off() {
        let caller = vec![
            ("USER".into(), "namdoo".into()),
            ("LANG".into(), "en_US.UTF-8".into()),
            ("TMPDIR".into(), "/tmp".into()),
            ("CLAUDECODE".into(), "1".into()),
            ("CODEX_THREAD_ID".into(), "t1".into()),
            ("AF_HOST_SESSION".into(), "s1".into()),
            ("DBUS_SESSION_BUS_ADDRESS".into(), "unix:path=/tmp/b".into()),
            ("GOOGLE_CLOUD_PROJECT".into(), "proj-1".into()),
            ("UNRELATED_SECRET".into(), "drop-me".into()),
        ];
        let env: BTreeMap<String, String> =
            build_acp_env("/usr/bin:/bin", Path::new("/Users/namdoo"), &caller)
                .unwrap()
                .into_iter()
                .collect();
        assert_eq!(env.get("HOME").map(String::as_str), Some("/Users/namdoo"));
        assert_eq!(env.get("PATH").map(String::as_str), Some("/usr/bin:/bin"));
        assert_eq!(
            env.get(DISABLE_AUTO_UPDATE_KEY).map(String::as_str),
            Some("true")
        );
        assert_eq!(
            env.get("GOOGLE_CLOUD_PROJECT").map(String::as_str),
            Some("proj-1")
        );
        for key in STRIPPED_ENV_KEYS {
            assert!(!env.contains_key(key), "must strip {key}");
        }
        assert!(!env.contains_key("UNRELATED_SECRET"));
    }

    #[test]
    fn permissions_select_only_allow_once_reject_four_fixed_tools_and_never_allow_always() {
        let opts = standard_options();
        let req = PermissionRequest {
            session_id: Some("s1".into()),
            tool_name: "run_command".into(),
            args: Some(json!({"CommandLine": "ls"}).as_object().cloned().unwrap()),
            options: opts.clone(),
        };
        assert_eq!(
            evaluate_permission(&req, |_, _| false),
            PermissionDecision::AllowOnce {
                option_id: "once".into()
            }
        );
        assert_eq!(
            evaluate_permission(&req, |_, _| true),
            PermissionDecision::RejectOnce {
                option_id: "reject".into(),
                reason: "boundary_rule_blocked",
            }
        );

        let no_allow_once = PermissionRequest {
            options: vec![
                PermissionOption {
                    option_id: "always".into(),
                    kind: "allow_always".into(),
                },
                PermissionOption {
                    option_id: "reject".into(),
                    kind: "reject_once".into(),
                },
            ],
            ..req.clone()
        };
        assert_eq!(
            evaluate_permission(&no_allow_once, |_, _| false),
            PermissionDecision::RejectOnce {
                option_id: "reject".into(),
                reason: "allow_once_unavailable",
            }
        );

        for (tool, args, expected_reason) in [
            (
                "run_command",
                json!({"CommandLine": "ls", "BypassSandbox": true}),
                "launcher_reject_bypass_sandbox",
            ),
            ("schedule", json!({}), "launcher_reject_schedule"),
            ("manage_task", json!({}), "launcher_reject_manage_task"),
            (
                "invoke_subagent",
                json!({"Subagents": [{"Workspace": "/other"}]}),
                "launcher_reject_subagent_workspace",
            ),
        ] {
            let r = PermissionRequest {
                session_id: Some("s1".into()),
                tool_name: tool.into(),
                args: Some(args.as_object().cloned().unwrap()),
                options: opts.clone(),
            };
            assert_eq!(
                evaluate_permission(&r, |_, _| false),
                PermissionDecision::RejectOnce {
                    option_id: "reject".into(),
                    reason: expected_reason,
                }
            );
        }

        let ask = PermissionRequest {
            session_id: Some("s1".into()),
            tool_name: "ask_question".into(),
            args: None,
            options: opts,
        };
        assert_eq!(
            evaluate_permission(&ask, |_, _| false),
            PermissionDecision::TurnEnd
        );
    }

    #[test]
    fn permissions_fail_closed_on_title_only_unknown_tool_and_malformed_bypass_or_subagents() {
        let opts = json!([
            {"optionId": "once", "kind": "allow_once"},
            {"optionId": "reject", "kind": "reject_once"}
        ]);

        let title_only = parse_permission_request(&json!({
            "sessionId": "s1",
            "toolCall": {"title": "Run command", "rawInput": {"CommandLine": "rm -rf /"}},
            "options": opts
        }))
        .unwrap();
        assert_eq!(title_only.tool_name, "");
        assert_eq!(
            evaluate_permission(&title_only, |_, _| false),
            PermissionDecision::RejectOnce {
                option_id: "reject".into(),
                reason: "unknown_acp_tool",
            }
        );

        let unknown_tool = parse_permission_request(&json!({
            "toolCall": {"name": "mystery_tool", "rawInput": {}},
            "options": opts
        }))
        .unwrap();
        assert_eq!(
            evaluate_permission(&unknown_tool, |_, _| false),
            PermissionDecision::RejectOnce {
                option_id: "reject".into(),
                reason: "unknown_acp_tool",
            }
        );

        for bad_raw in [json!(null), json!("string"), json!(["a"]), json!(42)] {
            let req = parse_permission_request(&json!({
                "toolCall": {"name": "read_file", "rawInput": bad_raw},
                "options": opts
            }))
            .unwrap();
            assert_eq!(
                evaluate_permission(&req, |_, _| false),
                PermissionDecision::RejectOnce {
                    option_id: "reject".into(),
                    reason: "missing_or_invalid_tool_args",
                },
                "rawInput={bad_raw}"
            );
        }

        for bad_bypass in [
            json!("true"),
            json!(1),
            json!({}),
            json!([]),
            json!("false"),
        ] {
            let req = parse_permission_request(&json!({
                "toolCall": {
                    "name": "run_command",
                    "rawInput": {"CommandLine": "echo ok", "BypassSandbox": bad_bypass}
                },
                "options": opts
            }))
            .unwrap();
            assert_eq!(
                evaluate_permission(&req, |_, _| false),
                PermissionDecision::RejectOnce {
                    option_id: "reject".into(),
                    reason: "launcher_reject_bypass_sandbox",
                },
                "BypassSandbox={bad_bypass}"
            );
        }

        for bad_subagents in [
            json!({"Workspace": "/other"}),
            json!(["not-an-object"]),
            json!("inline"),
        ] {
            let req = parse_permission_request(&json!({
                "toolCall": {
                    "name": "invoke_subagent",
                    "rawInput": {"Subagents": bad_subagents}
                },
                "options": opts
            }))
            .unwrap();
            assert_eq!(
                evaluate_permission(&req, |_, _| false),
                PermissionDecision::RejectOnce {
                    option_id: "reject".into(),
                    reason: "launcher_reject_subagent_workspace",
                },
                "Subagents={bad_subagents}"
            );
        }

        let dup_bypass = parse_permission_request(&json!({
            "toolCall": {
                "name": "run_command",
                "rawInput": {"CommandLine": "echo ok", "BypassSandbox": false, "bypassSandbox": true}
            },
            "options": opts
        }))
        .unwrap();
        assert_eq!(
            evaluate_permission(&dup_bypass, |_, _| false),
            PermissionDecision::RejectOnce {
                option_id: "reject".into(),
                reason: "launcher_reject_bypass_sandbox",
            }
        );

        for raw in [
            json!({"Subagents": null, "subagents": [{"Workspace": "/other"}]}),
            json!({"Subagents": [{"Workspace": null, "workspace": "/other"}]}),
        ] {
            let req = parse_permission_request(&json!({
                "toolCall": {"name": "invoke_subagent", "rawInput": raw},
                "options": opts
            }))
            .unwrap();
            assert_eq!(
                evaluate_permission(&req, |_, _| false),
                PermissionDecision::RejectOnce {
                    option_id: "reject".into(),
                    reason: "launcher_reject_subagent_workspace",
                }
            );
        }
    }

    #[test]
    fn tool_call_evidence_drops_secret_shaped_command_or_output() {
        let ok = map_tool_call_update(&json!({
            "sessionUpdate": "tool_call_update",
            "name": "run_command",
            "rawInput": {"CommandLine": "cargo test"},
            "rawOutput": {"exitCode": 0, "stdout": "ok"}
        }));
        assert_eq!(
            ok,
            ToolCallMapping::Recorded(StreamCommandEvidence {
                command: "cargo test".into(),
                exit_code: Some(0),
                source: "host_stream",
                exit_source: "stream",
            })
        );

        let secret = map_tool_call_update(&json!({
            "sessionUpdate": "tool_call_update",
            "name": "run_command",
            "rawInput": {"CommandLine": "env"},
            "rawOutput": "AIzaSyD12345678901234567890123456789012"
        }));
        assert_eq!(secret, ToolCallMapping::DroppedSecret);

        let snake = map_tool_call_update(&json!({
            "sessionUpdate": "tool_call_update",
            "name": "run_command",
            "rawInput": {"CommandLine": "echo ok"},
            "exit_code": 0
        }));
        assert_eq!(
            snake,
            ToolCallMapping::Recorded(StreamCommandEvidence {
                command: "echo ok".into(),
                exit_code: Some(0),
                source: "host_stream",
                exit_source: "stream",
            })
        );

        let conflict = map_tool_call_update(&json!({
            "sessionUpdate": "tool_call_update",
            "name": "run_command",
            "rawInput": {"CommandLine": "echo ok"},
            "exitCode": 0,
            "rawOutput": {"exitCode": 1}
        }));
        assert_eq!(
            conflict,
            ToolCallMapping::Recorded(StreamCommandEvidence {
                command: "echo ok".into(),
                exit_code: None,
                source: "host_stream",
                exit_source: "stream",
            })
        );
    }

    #[test]
    fn prompt_usage_keeps_usd_null_and_separates_unmapped_fields() {
        let usage = parse_prompt_usage(&json!({
            "model": "gemini-3-pro",
            "usage": {
                "inputTokens": 100,
                "outputTokens": 20,
                "thoughtTokens": 50,
                "cachedReadTokens": 10,
                "cachedWriteTokens": 5
            }
        }));
        assert_eq!(usage.input_tokens, Some(100));
        assert_eq!(usage.output_tokens, Some(20));
        assert_eq!(usage.thought_tokens_unmapped, Some(50));
        assert_eq!(usage.cached_read_tokens, Some(10));
        assert_eq!(usage.cached_write_tokens_unmapped, Some(5));
        assert_eq!(usage.model_observed.as_deref(), Some("gemini-3-pro"));
        assert_eq!(usage.usd, None);
    }
}
