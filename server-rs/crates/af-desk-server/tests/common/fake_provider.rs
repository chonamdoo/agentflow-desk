use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FakeCliMode {
    #[default]
    Ok,
    Slow,
    Fail,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct FakeCliSpec<'a> {
    pub mode: FakeCliMode,
    pub pid_file: Option<&'a Path>,
    pub grandchild_pid_file: Option<&'a Path>,
    pub env_names_file: Option<&'a Path>,
    pub sandbox_paths_file: Option<&'a Path>,
}

pub fn write_executable(path: &Path, body: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    fs::write(path, body).expect("write script");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod script");
}

pub fn build_universal_fake_cli(script_path: &Path, spec: &FakeCliSpec<'_>) {
    let pid_line = match spec.pid_file {
        Some(p) => format!("printf '%s\\n' \"$$\" > \"{}\"", p.display()),
        None => String::new(),
    };
    let env_names_line = match spec.env_names_file {
        Some(p) => format!("env | sed -n 's/=.*//p' > \"{}\"", p.display()),
        None => String::new(),
    };
    let sandbox_paths_line = match spec.sandbox_paths_file {
        Some(p) => format!(
            "printf 'HOME=%s\\nPATH=%s\\nAFDESK_DATA_DIR=%s\\nHTTP_PROXY=%s\\nHTTPS_PROXY=%s\\nALL_PROXY=%s\\n' \"${{HOME:-}}\" \"${{PATH:-}}\" \"${{AFDESK_DATA_DIR:-}}\" \"${{HTTP_PROXY:-}}\" \"${{HTTPS_PROXY:-}}\" \"${{ALL_PROXY:-}}\" > \"{}\"",
            p.display()
        ),
        None => String::new(),
    };
    let slow_body = match spec.grandchild_pid_file {
        Some(gc_path) => format!(
            "sleep 30 &\ngc_pid=$!\nprintf '%s\\n' \"$gc_pid\" > \"{}\"\nwait \"$gc_pid\"",
            gc_path.display()
        ),
        None => "sleep 30".to_string(),
    };
    let (codex_body, claude_body, agy_prompt_body) = match spec.mode {
        FakeCliMode::Slow => (slow_body.as_str(), slow_body.as_str(), slow_body.as_str()),
        FakeCliMode::Fail => (
            "printf '%s\\n' '{\"type\":\"error\",\"message\":\"simulated failure\"}' >&2\nexit 17",
            "printf '%s\\n' '{\"type\":\"result\",\"is_error\":true,\"result\":\"simulated failure\"}'\nexit 17",
            "printf '{\"jsonrpc\":\"2.0\",\"id\":%s,\"error\":{\"code\":-32000,\"message\":\"simulated failure\"}}\\n' \"$id\"\nexit 17",
        ),
        FakeCliMode::Ok => (
            "printf '%s\\n' '{\"type\":\"thread.started\",\"thread_id\":\"codex-th-1\"}'\nprintf '%s\\n' '{\"type\":\"item.completed\",\"item\":{\"type\":\"agent_message\",\"text\":\"conformance ok\"}}'",
            "printf '%s\\n' '{\"type\":\"result\",\"result\":\"conformance ok\",\"session_id\":\"claude-s-1\"}'",
            "printf '{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{\"sessionId\":\"agy-s-1\",\"update\":{\"sessionUpdate\":\"agent_message_chunk\",\"content\":{\"type\":\"text\",\"text\":\"conformance ok\"}}}}\\n'\nprintf '{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{\"stopReason\":\"end_turn\"}}\\n' \"$id\"",
        ),
    };
    let script = format!(
        r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
{pid_line}
{env_names_line}
{sandbox_paths_line}
if [ "${{1:-}}" = "acp" ]; then
  while IFS= read -r line; do
    id=$(printf '%s' "$line" | sed -n 's/^{{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
    case "$line" in
      *'"method":"initialize"'*)
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1,"agentCapabilities":{{"mcpCapabilities":{{"http":true}}}}}}}}\n' "$id" ;;
      *'"method":"session/new"'*)
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"agy-s-1"}}}}\n' "$id" ;;
      *'"method":"session/prompt"'*)
        {agy_prompt_body} ;;
      *'"method":"session/close"'*)
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "$id"
        exit 0 ;;
    esac
  done
  exit 0
fi
if [ "${{1:-}}" = "exec" ] || [ "${{2:-}}" = "exec" ]; then
  {codex_body}
  exit 0
fi
{claude_body}
"#
    );
    write_executable(script_path, &script);
}
