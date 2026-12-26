use std::collections::HashSet;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use sha2::{Digest, Sha256};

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

struct FakeCliCache {
    root: PathBuf,
    entries: HashSet<String>,
}

fn fake_cli_cache() -> &'static Mutex<FakeCliCache> {
    static CACHE: OnceLock<Mutex<FakeCliCache>> = OnceLock::new();
    CACHE.get_or_init(|| {
        let root = std::env::temp_dir().join(format!(
            "af-fake-cli-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&root).expect("create fake cli cache dir");
        Mutex::new(FakeCliCache {
            root,
            entries: HashSet::new(),
        })
    })
}

fn cached_script_path(body: &str) -> PathBuf {
    let digest = format!("{:x}", Sha256::digest(body.as_bytes()));
    let mut cache = fake_cli_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let cached = cache.root.join(&digest);
    if !cache.entries.contains(&digest) || !cached.exists() {
        let tmp = cache
            .root
            .join(format!(".{digest}.{}.tmp", uuid::Uuid::new_v4()));
        fs::write(&tmp, body).expect("write cached script");
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o555)).expect("chmod cached script");
        fs::rename(&tmp, &cached).expect("publish cached script");
        cache.entries.insert(digest);
    }
    cached
}

pub fn write_executable(path: &Path, body: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    let cached = cached_script_path(body);
    let _ = fs::remove_file(path);
    if fs::hard_link(&cached, path).is_err() {
        std::os::unix::fs::symlink(&cached, path).expect("link script");
    }
}

fn write_sidecar(script_path: &Path, suffix: &str, target: Option<&Path>) {
    let mut name = script_path.as_os_str().to_os_string();
    name.push(suffix);
    let sidecar = PathBuf::from(name);
    match target {
        Some(p) => {
            if let Some(parent) = sidecar.parent() {
                fs::create_dir_all(parent).expect("create sidecar parent dirs");
            }
            fs::write(&sidecar, p.display().to_string()).expect("write sidecar");
        }
        None => {
            let _ = fs::remove_file(&sidecar);
        }
    }
}

pub fn build_universal_fake_cli(script_path: &Path, spec: &FakeCliSpec<'_>) {
    let slow_body = "if [ -f \"$0.gc_pid_out\" ]; then\n  sleep 30 &\n  gc_pid=$!\n  printf '%s\\n' \"$gc_pid\" > \"$(cat \"$0.gc_pid_out\")\"\n  wait \"$gc_pid\"\nelse\n  sleep 30\nfi";
    let (codex_body, claude_body, agy_prompt_body) = match spec.mode {
        FakeCliMode::Slow => (slow_body, slow_body, slow_body),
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
if [ -f "$0.pid_out" ]; then printf '%s\n' "$$" > "$(cat "$0.pid_out")"; fi
if [ -f "$0.env_out" ]; then env | sed -n 's/=.*//p' > "$(cat "$0.env_out")"; fi
if [ -f "$0.sandbox_out" ]; then printf 'HOME=%s\nPATH=%s\nAFDESK_DATA_DIR=%s\nHTTP_PROXY=%s\nHTTPS_PROXY=%s\nALL_PROXY=%s\n' "${{HOME:-}}" "${{PATH:-}}" "${{AFDESK_DATA_DIR:-}}" "${{HTTP_PROXY:-}}" "${{HTTPS_PROXY:-}}" "${{ALL_PROXY:-}}" > "$(cat "$0.sandbox_out")"; fi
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
    write_sidecar(script_path, ".pid_out", spec.pid_file);
    write_sidecar(script_path, ".gc_pid_out", spec.grandchild_pid_file);
    write_sidecar(script_path, ".env_out", spec.env_names_file);
    write_sidecar(script_path, ".sandbox_out", spec.sandbox_paths_file);
}
