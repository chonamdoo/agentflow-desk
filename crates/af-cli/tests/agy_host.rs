use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use af_host::launcher::ManagedHost;
use af_sandbox::protect::HOST_CONFIG_NAMES;
use serde_json::{Value, json};

const FILE: &str = ".agents/hooks.json";
const GROUP: &str = "agent-flow";
const NAMES: [&str; 4] = ["run_command", "write_file", "edit_file", "read_file"];
const SESSION: &str = "6f1c2d3e-0000-4000-8000-000000000001";
const USER_TURN: &str = "PRIVATE-USER-TURN";
const HOST_NAMES: [&str; 6] = ["claude", "codex", "omp", "pi", "agy", "generic"];
const DEFAULT_COMPOSITION: &str = "figure-out@1";

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct TempDir(PathBuf);

impl TempDir {
    fn new(label: &str) -> Self {
        let base = fs::canonicalize(std::env::temp_dir()).unwrap_or_else(|_| std::env::temp_dir());
        let seq = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = base.join(format!(
            "af-agy-host-{label}-{}-{seq}-{ts}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct CmdOut {
    code: i32,
    stdout: String,
    stderr: String,
}

struct TestRepo {
    _tmp: TempDir,
    root: PathBuf,
    leader: PathBuf,
    home: PathBuf,
    common: PathBuf,
    binary: PathBuf,
}

struct ActiveRun {
    run: String,
    ws: String,
    path: PathBuf,
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates dir")
        .parent()
        .expect("repo root")
        .to_path_buf()
}

fn af_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_af"))
}

fn conformance_dir() -> PathBuf {
    repo_root().join("tests/fixtures/host/conformance")
}

fn agy_fixtures_dir() -> PathBuf {
    conformance_dir().join("agy")
}

fn clean_path() -> String {
    std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".to_owned())
}

fn run_bin(
    bin: &Path,
    args: &[&str],
    cwd: &Path,
    home: &Path,
    stdin_bytes: Option<&[u8]>,
    extra_env: &[(&str, &str)],
) -> CmdOut {
    let mut cmd = Command::new(bin);
    cmd.args(args)
        .current_dir(cwd)
        .env_clear()
        .env("PATH", clean_path())
        .env("HOME", home)
        .env("LC_ALL", "C")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if stdin_bytes.is_some() {
        cmd.stdin(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null());
    }
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    let mut child = cmd.spawn().expect("spawn binary");
    if let Some(bytes) = stdin_bytes {
        let mut sin = child.stdin.take().expect("stdin");
        let _ = sin.write_all(bytes);
    }
    let out = child.wait_with_output().expect("wait output");
    CmdOut {
        code: out.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

fn run_git(cwd: &Path, args: &[&str]) -> CmdOut {
    let out = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .env("GIT_AUTHOR_NAME", "test")
        .env("GIT_AUTHOR_EMAIL", "test@example.com")
        .env("GIT_COMMITTER_NAME", "test")
        .env("GIT_COMMITTER_EMAIL", "test@example.com")
        .output()
        .expect("run git");
    CmdOut {
        code: out.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

fn init_git_repo(dir: &Path, extra_files: &[(&str, &str)]) {
    fs::create_dir_all(dir).expect("mkdir leader");
    assert_eq!(run_git(dir, &["init", "-b", "main"]).code, 0);
    assert_eq!(run_git(dir, &["config", "user.name", "test"]).code, 0);
    assert_eq!(
        run_git(dir, &["config", "user.email", "test@example.com"]).code,
        0
    );
    fs::write(dir.join("README.md"), "base\n").expect("write readme");
    for (rel, body) in extra_files {
        let target = dir.join(rel);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).expect("mkdir file parent");
        }
        fs::write(&target, body).expect("write extra file");
    }
    assert_eq!(run_git(dir, &["add", "."]).code, 0);
    assert_eq!(run_git(dir, &["commit", "-m", "init"]).code, 0);
}

fn setup_repo(
    label: &str,
    install_args: &[&str],
    extra_files: &[(&str, &str)],
) -> (TestRepo, CmdOut) {
    let tmp = TempDir::new(label);
    let root = tmp.path().to_path_buf();
    let leader = root.join("leader");
    let home = root.join("home");
    fs::create_dir_all(&home).expect("mkdir home");
    init_git_repo(&leader, extra_files);
    let mut args = vec!["install"];
    args.extend_from_slice(install_args);
    let installed = run_bin(&af_bin(), &args, &leader, &home, None, &[]);
    assert_eq!(
        installed.code, 0,
        "install failed: {}\n{}",
        installed.stdout, installed.stderr
    );
    let common_out = run_git(&leader, &["rev-parse", "--git-common-dir"]);
    assert_eq!(common_out.code, 0);
    let raw_common = PathBuf::from(common_out.stdout.trim());
    let common = if raw_common.is_absolute() {
        raw_common
    } else {
        fs::canonicalize(leader.join(raw_common)).expect("canonical common")
    };
    let binary = common.join("agent-flow/kit/bin/af");
    (
        TestRepo {
            _tmp: tmp,
            root,
            leader,
            home,
            common,
            binary,
        },
        installed,
    )
}

impl TestRepo {
    fn af(&self, args: &[&str]) -> CmdOut {
        run_bin(&self.binary, args, &self.leader, &self.home, None, &[])
    }

    fn ok_start(&self, extra: &[&str]) -> (Value, ActiveRun) {
        let mut args = vec!["start", "--composition", DEFAULT_COMPOSITION];
        args.extend_from_slice(extra);
        let res = self.af(&args);
        assert_eq!(res.code, 0, "start failed: {}\n{}", res.stdout, res.stderr);
        let first = res.stdout.lines().next().expect("start json line");
        let body: Value = serde_json::from_str(first).expect("parse start json");
        let run = body["run"].as_str().expect("run id").to_owned();
        let ws = body["ws"]["name"]
            .as_str()
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| format!("int-{run}"));
        let path = body["ws"]["path"]
            .as_str()
            .map(PathBuf::from)
            .unwrap_or_else(|| self.root.join(&ws));
        (body, ActiveRun { run, ws, path })
    }

    fn status(&self, extra: &[&str]) -> Value {
        let mut args = vec!["status"];
        args.extend_from_slice(extra);
        let res = self.af(&args);
        assert_eq!(res.code, 0, "status failed: {}\n{}", res.stdout, res.stderr);
        let first = res.stdout.lines().next().expect("status json");
        serde_json::from_str(first).expect("parse status json")
    }

    fn hook(&self, name: &str, host: &str, input: &[u8], cwd: &Path) -> CmdOut {
        run_bin(
            &self.binary,
            &["hook", name, "--host", host],
            cwd,
            &self.home,
            Some(input),
            &[],
        )
    }

    fn hook_env(
        &self,
        name: &str,
        host: &str,
        input: &[u8],
        cwd: &Path,
        extra_env: &[(&str, &str)],
    ) -> CmdOut {
        run_bin(
            &self.binary,
            &["hook", name, "--host", host],
            cwd,
            &self.home,
            Some(input),
            extra_env,
        )
    }

    fn kit_json(&self) -> Value {
        let text =
            fs::read_to_string(self.common.join("agent-flow/kit/kit.json")).expect("kit.json");
        serde_json::from_str(&text).expect("parse kit.json")
    }

    fn exclude_lines(&self) -> Vec<String> {
        let path = self.common.join("info/exclude");
        fs::read_to_string(path)
            .unwrap_or_default()
            .lines()
            .map(ToOwned::to_owned)
            .collect()
    }

    fn agy_group(&self) -> Value {
        let text = fs::read_to_string(self.leader.join(FILE)).expect("hooks.json");
        let parsed: Value = serde_json::from_str(&text).expect("parse hooks.json");
        parsed[GROUP].clone()
    }

    fn agy_commands(&self) -> Vec<String> {
        let group = self.agy_group();
        let mut out = Vec::new();
        if let Some(obj) = group.as_object() {
            for blocks in obj.values() {
                if let Some(arr) = blocks.as_array() {
                    for b in arr {
                        if let Some(hooks) = b.get("hooks").and_then(Value::as_array) {
                            for h in hooks {
                                if let Some(c) = h.get("command").and_then(Value::as_str) {
                                    out.push(c.to_owned());
                                }
                            }
                        }
                    }
                }
            }
        }
        out
    }

    fn live_binding_count(&self, run: &str) -> usize {
        let path = self
            .common
            .join("agent-flow/runs")
            .join(run)
            .join("bindings.jsonl");
        let Ok(text) = fs::read_to_string(path) else {
            return 0;
        };
        text.lines().filter(|l| !l.trim().is_empty()).count()
    }

    fn spool_line_count(&self, ws: &Path) -> usize {
        let path = ws.join(".agent-flow/spool/commands.jsonl");
        let Ok(text) = fs::read_to_string(path) else {
            return 0;
        };
        text.lines().filter(|l| !l.trim().is_empty()).count()
    }

    fn ledger_records(&self, run: &str) -> Vec<Value> {
        let path = self
            .common
            .join("agent-flow/runs")
            .join(run)
            .join("ledger.jsonl");
        fs::read_to_string(path)
            .expect("ledger.jsonl")
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| serde_json::from_str(l).expect("ledger line"))
            .collect()
    }
}

fn fill_value(node: &Value, vars: &BTreeMap<String, String>) -> Value {
    match node {
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(k, v)| (k.clone(), fill_value(v, vars)))
                .collect(),
        ),
        Value::Array(arr) => Value::Array(arr.iter().map(|v| fill_value(v, vars)).collect()),
        Value::String(s) => {
            let mut out = s.clone();
            for (k, v) in vars {
                out = out.replace(&format!("${{{k}}}"), v);
            }
            Value::String(out)
        }
        other => other.clone(),
    }
}

fn load_fixture_payload(rel: &str, overrides: &[(&str, &str)]) -> Value {
    let raw = fs::read_to_string(conformance_dir().join(rel)).expect("read fixture");
    let doc: Value = serde_json::from_str(&raw).expect("parse fixture");
    let mut vars = BTreeMap::from([
        ("SESSION".to_owned(), SESSION.to_owned()),
        ("HOME".to_owned(), "/home/u".to_owned()),
        ("CWD".to_owned(), "/repo".to_owned()),
        ("COMMAND".to_owned(), "pytest -q".to_owned()),
        ("PATH".to_owned(), "/repo/a.txt".to_owned()),
    ]);
    for (k, v) in overrides {
        vars.insert((*k).to_owned(), (*v).to_owned());
    }
    fill_value(&doc["payload"], &vars)
}

fn agy_payload(name: &str, overrides: &[(&str, &str)]) -> Value {
    load_fixture_payload(&format!("agy/{name}.json"), overrides)
}

fn capabilities_json(cwd: &Path, host: &str) -> Value {
    let res = run_bin(
        &af_bin(),
        &["host", "capabilities", "--host", host],
        cwd,
        cwd,
        None,
        &[],
    );
    assert_eq!(res.code, 0, "capabilities {host} failed: {}", res.stderr);
    serde_json::from_str(&res.stdout).expect("parse capabilities")
}

fn normalize_json(cwd: &Path, host: &str, payload: &Value) -> Value {
    let bytes = serde_json::to_vec(payload).expect("encode payload");
    let res = run_bin(
        &af_bin(),
        &["host", "normalize", "--host", host],
        cwd,
        cwd,
        Some(&bytes),
        &[],
    );
    assert_eq!(res.code, 0, "normalize {host} failed: {}", res.stderr);
    serde_json::from_str(&res.stdout).expect("parse normalized")
}

fn expect_json_out(res: &CmdOut) -> Value {
    assert_eq!(res.code, 0, "rc={}, stderr={}", res.code, res.stderr);
    assert!(res.stderr.is_empty(), "unexpected stderr: {}", res.stderr);
    assert!(res.stdout.ends_with('\n'), "stdout={:?}", res.stdout);
    assert_eq!(
        res.stdout.matches('\n').count(),
        1,
        "stdout={:?}",
        res.stdout
    );
    serde_json::from_str(&res.stdout).expect("parse hook stdout json")
}

fn tree_snapshot(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    if !root.exists() {
        return out;
    }
    fn walk(base: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let rel = path.strip_prefix(base).expect("strip").to_path_buf();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.is_dir() {
                walk(base, &path, out);
            } else if meta.is_file() {
                out.insert(rel, fs::read(&path).unwrap_or_default());
            } else if meta.file_type().is_symlink() {
                let target = fs::read_link(&path)
                    .map(|p| p.to_string_lossy().into_owned().into_bytes())
                    .unwrap_or_default();
                out.insert(rel, target);
            }
        }
    }
    walk(root, root, &mut out);
    out
}

fn walk_files(root: &Path, pred: &dyn Fn(&Path) -> bool) -> Vec<PathBuf> {
    let mut out = Vec::new();
    fn visit(dir: &Path, pred: &dyn Fn(&Path) -> bool, out: &mut Vec<PathBuf>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.is_dir() {
                if path.file_name().and_then(|n| n.to_str()) == Some("target") {
                    continue;
                }
                visit(&path, pred, out);
            } else if meta.is_file() && pred(&path) {
                out.push(path);
            }
        }
    }
    visit(root, pred, &mut out);
    out.sort();
    out
}

fn load_conformance_asset() -> Value {
    let text = fs::read_to_string(repo_root().join("assets/conformance.json")).expect("asset");
    serde_json::from_str(&text).expect("parse conformance.json")
}

fn load_catalog() -> Value {
    let text = fs::read_to_string(conformance_dir().join("catalog.json")).expect("catalog");
    serde_json::from_str(&text).expect("parse catalog.json")
}

fn derive_grades(row: &Value, caps: &Value) -> Value {
    let checks = row["checks"].as_object().expect("checks map");
    let ld_ok = checks.values().all(|c| c["ld"] != "no_adapter");
    let lh: Vec<&str> = checks
        .values()
        .filter_map(|c| c["lh"].as_str())
        .filter(|v| *v != "not_applicable")
        .collect();
    let measured = !lh.is_empty() && lh.iter().all(|v| *v == "pass");
    let complete = checks.values().all(|c| c["ld"] != "deferred");
    let delta = caps["degraded_delta"].as_array().expect("delta");
    let mut grades = serde_json::Map::new();
    for role in ["session", "worker", "reviewer"] {
        let avail = caps["roles"][role]["available"].as_bool().unwrap_or(false);
        let grade = if !avail || !ld_ok {
            "unsupported"
        } else if !delta.is_empty() || !measured || !complete {
            "degraded"
        } else {
            "full"
        };
        grades.insert(role.to_owned(), Value::String(grade.to_owned()));
    }
    Value::Object(grades)
}

#[test]
fn test_agy_adapter_declaration_is_unmeasured_and_degraded() {
    let tmp = TempDir::new("decl");
    let caps = capabilities_json(tmp.path(), "agy");
    assert_eq!(caps["host"], "agy");
    assert_eq!(caps["known_hosts"], json!(HOST_NAMES));
    assert_eq!(caps["adapters"], json!(HOST_NAMES));
    assert_eq!(
        caps["provides"],
        json!([
            "hook_events",
            "post_tool_failure_event",
            "local_registration_file",
            "session_id",
            "headless"
        ])
    );
    assert_eq!(caps["roles"]["session"]["available"], true);
    assert_eq!(caps["roles"]["worker"]["available"], false);
    assert_eq!(caps["roles"]["reviewer"]["available"], false);
    assert_eq!(caps["roles"]["session"]["required"], json!([]));
    assert_eq!(
        caps["registration"],
        json!([{
            "file": FILE,
            "form": "machine_local",
            "scope": "cwd",
            "local_only": false,
            "exclude_needed": true,
            "skill_links": []
        }])
    );
    assert_eq!(
        caps["events"],
        json!({
            "registered": ["pre_tool"],
            "declared": ["pre_tool", "post_tool", "post_tool_failure", "stop", "session_start"]
        })
    );
    assert_eq!(
        caps["degraded_delta"],
        json!([
            "tripwire",
            "spool",
            "binding",
            "takeover_exclusivity",
            "guidance",
            "render_reinject",
            "stop_notice",
            "usage_budget",
            "r2",
            "skill_export"
        ])
    );
    assert!(caps["usage"].is_null());
    assert_eq!(caps["session_id"], "payload");
    assert_eq!(caps["block_signal"], "json_decision_deny");
    assert_eq!(caps["post_tool_result"], "host_reported");
    assert_eq!(caps["command_tools"], json!(["run_command"]));
    assert_eq!(caps["command_matcher"], NAMES.join("|"));
    assert_eq!(caps["write_tools"], json!(["write_file"]));
    assert_eq!(caps["edit_tools"], json!(["edit_file"]));
    assert_eq!(caps["read_tools"], json!(["read_file"]));
    let asset = load_conformance_asset();
    assert_eq!(
        asset["hosts"]["agy"]["grades"],
        json!({"session": "degraded", "worker": "unsupported", "reviewer": "unsupported"})
    );
}

#[test]
fn test_system_message_placement_belongs_to_agy_alone() {
    let tmp = TempDir::new("placement");
    let mut system_msg_hosts = Vec::new();
    let mut agy_inject = Value::Null;
    for host in HOST_NAMES {
        let inject = capabilities_json(tmp.path(), host)["inject_render"].clone();
        if inject["placement"] == "system_message" {
            system_msg_hosts.push(host);
        }
        if host == "agy" {
            agy_inject = inject;
        }
    }
    assert_eq!(system_msg_hosts, vec!["agy"]);
    assert_eq!(
        agy_inject,
        json!({"placement": "system_message", "max_bytes": null, "reinject_on": []})
    );
}

#[test]
fn test_agy_spawn_gate_and_provider_set_are_unchanged() {
    let (rp, _) = setup_repo("spawn-gate", &["--hosts", "agy"], &[]);
    let start_res = rp.af(&[
        "start",
        "--composition",
        DEFAULT_COMPOSITION,
        "--provider",
        "agy",
    ]);
    assert_ne!(start_res.code, 0);
    let combined = format!("{}{}", start_res.stdout, start_res.stderr);
    assert!(
        combined.contains("must be `claude` or `codex`"),
        "{combined}"
    );
    let runs_dir = rp.common.join("agent-flow/runs");
    assert!(
        !runs_dir.exists() || fs::read_dir(&runs_dir).unwrap().next().is_none(),
        "no run should be created when --provider agy is refused"
    );
    let refused = rp.af(&[
        "run-tasks",
        "--run",
        "0190a7a0-0000-7000-8000-000000000001",
        "--provider",
        "agy",
    ]);
    assert_eq!(refused.code, 2);
    assert!(refused.stderr.contains("unknown or unsupported command"));
    let usage = refused
        .stderr
        .split(" | ")
        .find(|usage| usage.contains("af run-tasks --run <uuidv7> --provider <id>"))
        .expect("run-tasks usage");
    assert!(!usage.contains("agy"), "{usage}");
}

#[test]
fn test_agy_payload_fixtures_are_documented_examples_for_every_event_and_decision() {
    let expected: BTreeSet<&str> = [
        "session_start",
        "pre_tool_use_run_command",
        "pre_tool_use_write_file",
        "pre_tool_use_edit_file",
        "pre_tool_use_read_file",
        "post_tool_use",
        "post_tool_use_failure",
        "pre_invocation",
        "post_invocation",
        "stop",
        "stop_busy",
        "stop_continuing",
        "decisions",
    ]
    .into_iter()
    .collect();
    let files: Vec<PathBuf> = fs::read_dir(agy_fixtures_dir())
        .expect("read fixtures dir")
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("json"))
        .collect();
    let stems: BTreeSet<String> = files
        .iter()
        .map(|p| p.file_stem().unwrap().to_str().unwrap().to_owned())
        .collect();
    assert_eq!(stems.len(), expected.len());
    for name in &expected {
        assert!(stems.contains(*name), "missing fixture {name}");
    }
    let mut events = BTreeSet::new();
    for path in &files {
        let stem = path.file_stem().unwrap().to_str().unwrap();
        let doc: Value = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
        assert_eq!(doc["source"], "documented", "{stem}");
        let about = doc["_about"].as_str().unwrap().to_ascii_lowercase();
        assert!(
            !about.contains("captured") || about.contains("not captured") || stem == "decisions",
            "{stem}: {about}"
        );
        if stem != "decisions" {
            events.insert(doc["payload"]["hookEventName"].as_str().unwrap().to_owned());
        }
    }
    let expected_events: BTreeSet<String> = [
        "SessionStart",
        "PreToolUse",
        "PostToolUse",
        "PreInvocation",
        "PostInvocation",
        "Stop",
    ]
    .into_iter()
    .map(ToOwned::to_owned)
    .collect();
    assert_eq!(events, expected_events);
    let decisions: Value = serde_json::from_str::<Value>(
        &fs::read_to_string(agy_fixtures_dir().join("decisions.json")).unwrap(),
    )
    .unwrap()["decisions"]
        .clone();
    assert_eq!(decisions["pre_tool_allow"], json!({"decision": "allow"}));
    let deny_obj = decisions["pre_tool_deny"].as_object().unwrap();
    assert_eq!(deny_obj.len(), 2);
    assert_eq!(deny_obj.get("decision"), Some(&json!("deny")));
    assert!(deny_obj.contains_key("reason"));
    assert_eq!(decisions["post_tool"], json!({}));
    assert_eq!(decisions["pre_invocation"], json!({}));
    assert_eq!(
        decisions["stop_idle_busy_or_continuing"],
        json!({"decision": "allow"})
    );
}

#[test]
fn test_agy_adapter_normalizes_documented_payloads() {
    let tmp = TempDir::new("norm");
    let run = normalize_json(
        tmp.path(),
        "agy",
        &agy_payload(
            "pre_tool_use_run_command",
            &[("COMMAND", "rm -rf /x"), ("CWD", "/repo")],
        ),
    );
    assert_eq!(run["event"], "pre_tool");
    assert_eq!(
        run["tool"],
        json!({"class": "command", "name_raw": "run_command"})
    );
    assert_eq!(run["command"], "rm -rf /x");
    assert_eq!(run["host"], "agy");
    assert_eq!(run["session_id"], SESSION);
    assert_eq!(run["tool_use_id"], "call-1");
    assert_eq!(run["cwd"], "/repo");
    assert!(
        run["transcript_path"]
            .as_str()
            .unwrap()
            .ends_with("/.system_generated/logs/transcript.jsonl")
    );
    assert!(run["unrecognized_payload"].is_null());
    assert!(run["agent_id"].is_null());
    assert!(run["permission_mode"].is_null());
    assert!(run["exit_code"].is_null());
    assert_eq!(run["exit_source"], "none");
    assert!(run["host_reported_success"].is_null());

    for (fixture, cls) in [
        ("write_file", "write"),
        ("edit_file", "edit"),
        ("read_file", "read"),
    ] {
        let ev = normalize_json(
            tmp.path(),
            "agy",
            &agy_payload(
                &format!("pre_tool_use_{fixture}"),
                &[("PATH", "/repo/a.txt")],
            ),
        );
        assert_eq!(ev["tool"]["class"], cls);
        assert_eq!(ev["tool"]["name_raw"], fixture);
        assert_eq!(ev["paths"], json!(["/repo/a.txt"]));
        assert!(ev["command"].is_null());
    }

    let ok = normalize_json(tmp.path(), "agy", &agy_payload("post_tool_use", &[]));
    assert_eq!(ok["event"], "post_tool");
    assert!(ok["exit_code"].is_null());
    assert_eq!(ok["exit_source"], "none");
    assert_eq!(ok["host_reported_success"], true);
    assert_eq!(ok["output_lines"], json!([]));

    let failed = normalize_json(
        tmp.path(),
        "agy",
        &agy_payload("post_tool_use_failure", &[]),
    );
    assert_eq!(failed["event"], "post_tool_failure");
    assert_eq!(failed["exit_code"], 1);
    assert_eq!(failed["exit_source"], "failure_error");
    assert_eq!(failed["host_reported_success"], false);
    assert_eq!(failed["output_lines"], json!([]));

    for (error, code) in [
        ("exit status 7", Some(7)),
        ("boom", None),
        ("exit status 1\nmore", None),
        ("Exit code 7", None),
        ("exit status 999", None),
        ("exit status -1", None),
    ] {
        let mut p = agy_payload("post_tool_use", &[]);
        p["error"] = json!(error);
        let ev = normalize_json(tmp.path(), "agy", &p);
        assert_eq!(ev["event"], "post_tool_failure", "{error}");
        assert_eq!(ev["exit_code"], json!(code), "{error}");
        assert_eq!(
            ev["exit_source"] == "failure_error",
            code.is_some(),
            "{error}"
        );
    }

    let stop = normalize_json(tmp.path(), "agy", &agy_payload("stop", &[]));
    assert_eq!(stop["event"], "stop");
    assert_eq!(stop["session_id"], SESSION);
    assert!(stop["session_source"].is_null());
    assert_eq!(
        normalize_json(tmp.path(), "agy", &agy_payload("session_start", &[]))["event"],
        "session_start"
    );
    for fixture in ["pre_invocation", "post_invocation"] {
        let ev = normalize_json(tmp.path(), "agy", &agy_payload(fixture, &[]));
        assert_eq!(ev["event"], "unknown", "{fixture}");
        assert_eq!(
            ev["unrecognized_payload"]["reason"], "unknown_event",
            "{fixture}"
        );
    }

    let mut foreign_p = agy_payload("pre_tool_use_run_command", &[]);
    foreign_p["toolCall"] = json!({"id": "t", "name": "list_dir", "args": {}});
    let foreign = normalize_json(tmp.path(), "agy", &foreign_p);
    assert_eq!(foreign["tool"]["class"], "other");
    assert_eq!(foreign["unrecognized_payload"]["reason"], "unknown_tool");

    let mut every = Vec::new();
    for entry in fs::read_dir(agy_fixtures_dir()).unwrap().flatten() {
        let p = entry.path();
        if p.extension().and_then(|e| e.to_str()) == Some("json") {
            let stem = p.file_stem().unwrap().to_str().unwrap();
            if stem != "decisions" {
                every.push(normalize_json(tmp.path(), "agy", &agy_payload(stem, &[])));
            }
        }
    }
    let dumped = serde_json::to_string(&every).unwrap();
    assert!(!dumped.contains(USER_TURN));
    assert!(!dumped.contains("lastUserInput"));

    let flat = normalize_json(
        tmp.path(),
        "agy",
        &json!({"hookEventName": "PreToolUse", "name": "run_command", "args": {"CommandLine": "ls"}}),
    );
    assert_eq!(flat["tool"]["class"], "none");
    assert!(flat["command"].is_null());
}

#[test]
fn test_agy_user_turn_is_never_read_stored_or_logged() {
    let (rp, _) = setup_repo("user-turn", &["--hosts", "agy"], &[]);
    let (_, run) = rp.ok_start(&[]);
    let cwd_str = run.path.to_string_lossy().into_owned();
    let leader_readme = format!("{}/README.md", rp.leader.display());
    for (name, fixture) in [
        ("guard-host-worktree", "pre_tool_use_write_file"),
        ("guard-protected-branch", "pre_tool_use_run_command"),
        ("bind-host-worktree", "post_tool_use"),
        ("spool-command-run", "post_tool_use_failure"),
        ("worktree-tripwire", "post_tool_use"),
        ("session-render", "session_start"),
        ("stop-gate", "stop"),
        ("session-compacting", "pre_invocation"),
    ] {
        let data = agy_payload(
            fixture,
            &[
                ("CWD", &cwd_str),
                ("COMMAND", "git status"),
                ("PATH", &leader_readme),
            ],
        );
        assert_eq!(data["lastUserInput"], USER_TURN);
        let res = rp.hook(name, "agy", &serde_json::to_vec(&data).unwrap(), &run.path);
        assert_eq!(res.code, 0, "{name}: {}", res.stderr);
    }
    let leaked: Vec<PathBuf> = walk_files(&rp.root, &|p| {
        fs::read(p)
            .map(|b| {
                b.windows(USER_TURN.len())
                    .any(|w| w == USER_TURN.as_bytes())
            })
            .unwrap_or(false)
    });
    assert!(leaked.is_empty(), "USER_TURN leaked into {leaked:?}");
}

#[test]
fn test_agy_pre_tool_guard_answers_decision_json() {
    let (rp, _) = setup_repo("pre-tool-guard", &["--hosts", "agy"], &[]);
    let (_, run) = rp.ok_start(&[]);
    let cwd_str = run.path.to_string_lossy().into_owned();
    let leader_readme = format!("{}/README.md", rp.leader.display());
    let outside_own = format!("{}/outside/own.txt", rp.root.display());
    let rm_leader = format!("rm -rf {}", rp.leader.display());

    let guard = |fixture: &str, extra: &[(&str, &str)]| -> Value {
        let mut overrides = vec![("CWD", cwd_str.as_str())];
        overrides.extend_from_slice(extra);
        let data = agy_payload(fixture, &overrides);
        expect_json_out(&rp.hook(
            "guard-host-worktree",
            "agy",
            &serde_json::to_vec(&data).unwrap(),
            &run.path,
        ))
    };

    for fixture in ["pre_tool_use_write_file", "pre_tool_use_edit_file"] {
        let body = guard(fixture, &[("PATH", &leader_readme)]);
        let keys: BTreeSet<&str> = body
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys, BTreeSet::from(["decision", "reason"]));
        assert_eq!(body["decision"], "deny");
        assert!(
            body["reason"]
                .as_str()
                .unwrap()
                .contains("[protected_path_literal]")
        );
    }
    let destructive = guard("pre_tool_use_run_command", &[("COMMAND", &rm_leader)]);
    assert_eq!(destructive["decision"], "deny");
    assert!(
        destructive["reason"]
            .as_str()
            .unwrap()
            .contains("[destructive_command_reach]")
    );
    assert_eq!(
        guard("pre_tool_use_read_file", &[("PATH", &leader_readme)]),
        json!({"decision": "allow"})
    );
    assert_eq!(
        guard("pre_tool_use_write_file", &[("PATH", &outside_own)]),
        json!({"decision": "allow"})
    );
    assert_eq!(
        guard("pre_tool_use_run_command", &[("COMMAND", "git status")]),
        json!({"decision": "allow"})
    );
    let branch_data = agy_payload(
        "pre_tool_use_run_command",
        &[("CWD", &cwd_str), ("COMMAND", "git status")],
    );
    let branch = expect_json_out(&rp.hook(
        "guard-protected-branch",
        "agy",
        &serde_json::to_vec(&branch_data).unwrap(),
        &run.path,
    ));
    assert_eq!(branch, json!({"decision": "allow"}));
    for body in [&destructive, &branch] {
        let keys: BTreeSet<&str> = body
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert!(keys.is_subset(&BTreeSet::from(["decision", "reason"])));
        assert!(matches!(body["decision"].as_str(), Some("allow" | "deny")));
    }
}

#[test]
fn test_agy_judge_failure_is_allow_with_the_required_decision_field() {
    let (rp, _) = setup_repo("judge-fail-open", &["--hosts", "agy"], &[]);
    let (_, run) = rp.ok_start(&[]);
    let cwd_str = run.path.to_string_lossy().into_owned();
    let allow = "{\"decision\":\"allow\"}\n";
    for raw in [
        b"not json".as_slice(),
        b"[1, 2]".as_slice(),
        b"".as_slice(),
        b"{\"hookEventName\":\"PreToolUse\"}".as_slice(),
    ] {
        let res = rp.hook("guard-host-worktree", "agy", raw, &run.path);
        assert_eq!(
            (res.code, res.stdout.as_str()),
            (0, allow),
            "{}",
            res.stderr
        );
    }
    let mut unknown_tool = agy_payload("pre_tool_use_run_command", &[("CWD", &cwd_str)]);
    unknown_tool["toolCall"] = json!({"id": "t", "name": "list_dir", "args": {}});
    let mut unknown_event = unknown_tool.clone();
    unknown_event["hookEventName"] = json!("PreInvocation");
    for data in [&unknown_tool, &unknown_event] {
        let res = rp.hook(
            "guard-host-worktree",
            "agy",
            &serde_json::to_vec(data).unwrap(),
            &run.path,
        );
        assert_eq!((res.code, res.stdout.as_str()), (0, allow));
    }
    fs::remove_file(rp.common.join("agent-flow/kit/kit.json")).expect("unlink kit.json");
    let leader_readme = format!("{}/README.md", rp.leader.display());
    let write_data = agy_payload(
        "pre_tool_use_write_file",
        &[("CWD", &cwd_str), ("PATH", &leader_readme)],
    );
    let foreign = rp.hook(
        "guard-host-worktree",
        "agy",
        &serde_json::to_vec(&write_data).unwrap(),
        &run.path,
    );
    assert_eq!((foreign.code, foreign.stdout.as_str()), (0, allow));
    assert!(
        foreign.stderr.contains("no judgement made"),
        "{}",
        foreign.stderr
    );
}

#[test]
fn test_agy_non_pre_tool_hooks_answer_empty_json_and_bind_nothing() {
    let (rp, _) = setup_repo("non-pre-tool", &["--hosts", "agy"], &[]);
    let (_, run) = rp.ok_start(&[]);
    let cwd_str = run.path.to_string_lossy().into_owned();
    let cmd = format!("af continue --worktree {}", run.ws);
    let live_status = rp.af(&["status", "--worktree", &run.ws]);
    assert_eq!(live_status.code, 0, "{}", live_status.stderr);
    assert!(
        live_status.stdout.contains("status_json: ")
            && live_status.stdout.contains("next_command: "),
        "{}",
        live_status.stdout
    );
    let lifecycle_stdout = format!(
        "{}continue_receipt: {{\"schema\":1,\"verb\":\"continue\",\"run\":\"{}\",\"exit\":0}}\n",
        live_status.stdout, run.run
    );
    let mut bind_data = agy_payload("post_tool_use", &[("CWD", &cwd_str), ("COMMAND", &cmd)]);
    bind_data["toolCall"]["args"]["Output"] = json!(lifecycle_stdout);
    bind_data["toolOutput"] = json!(lifecycle_stdout);
    for name in [
        "bind-host-worktree",
        "spool-command-run",
        "worktree-tripwire",
        "comment-checker",
    ] {
        let out = expect_json_out(&rp.hook(
            name,
            "agy",
            &serde_json::to_vec(&bind_data).unwrap(),
            &run.path,
        ));
        assert_eq!(out, json!({}), "{name}");
    }
    let ss_data = agy_payload("session_start", &[("CWD", &cwd_str)]);
    assert_eq!(
        expect_json_out(&rp.hook(
            "session-render",
            "agy",
            &serde_json::to_vec(&ss_data).unwrap(),
            &run.path,
        )),
        json!({})
    );
    assert_eq!(rp.live_binding_count(&run.run), 0);
    assert_eq!(rp.spool_line_count(&run.path), 0);
}

#[test]
fn test_agy_stop_is_notice_only_and_never_blocks() {
    let (rp, _) = setup_repo("stop-notice", &["--hosts", "agy"], &[]);
    let spec_file = rp.root.join("spec.md");
    fs::write(
        &spec_file,
        "# Spec\n\n- S1: criterion one (verify: manual)\n",
    )
    .unwrap();
    let start_res = rp.af(&[
        "start",
        "--composition",
        "core-stage1@1",
        "--spec",
        spec_file.to_str().unwrap(),
    ]);
    assert_eq!(
        start_res.code, 0,
        "core-stage1 start failed: {}\n{}",
        start_res.stdout, start_res.stderr
    );
    let body: Value = serde_json::from_str(start_res.stdout.lines().next().unwrap()).unwrap();
    let run_id = body["run"].as_str().unwrap().to_owned();
    let ws_path = PathBuf::from(body["ws"]["path"].as_str().unwrap());

    assert_eq!(rp.af(&["continue", "--run", &run_id]).code, 0);
    let plan_file = rp.root.join("plan.json");
    fs::write(
        &plan_file,
        serde_json::to_string(&json!({
            "schema": 1,
            "spec_rev": 1,
            "tasks": [{
                "task_id": "t1",
                "title": "the work",
                "criteria": ["S1"],
                "write_scope": ["**"]
            }]
        }))
        .unwrap(),
    )
    .unwrap();
    let submitted = rp.af(&[
        "plan",
        "submit",
        plan_file.to_str().unwrap(),
        "--run",
        &run_id,
    ]);
    assert_eq!(
        submitted.code, 0,
        "{}\n{}",
        submitted.stdout, submitted.stderr
    );
    let to_work = rp.af(&["continue", "--run", &run_id]);
    assert_eq!(to_work.code, 0, "{}\n{}", to_work.stdout, to_work.stderr);

    fs::write(ws_path.join("a.txt"), "done\n").unwrap();
    assert_eq!(run_git(&ws_path, &["add", "a.txt"]).code, 0);
    assert_eq!(run_git(&ws_path, &["commit", "-m", "work commit"]).code, 0);

    let status_body = rp.status(&["--run", &run_id]);
    let row = status_body["runs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["run"] == run_id)
        .expect("active run row");
    assert!(
        row["next_command"]
            .as_str()
            .unwrap_or("")
            .contains("continue"),
        "expected pending controller step (continue -> verify), got {row}"
    );

    let cwd_str = ws_path.to_string_lossy().into_owned();
    for fixture in ["stop", "stop_busy", "stop_continuing"] {
        let data = agy_payload(fixture, &[("CWD", &cwd_str)]);
        let res = rp.hook(
            "stop-gate",
            "agy",
            &serde_json::to_vec(&data).unwrap(),
            &ws_path,
        );
        assert_eq!(
            (res.code, res.stdout.as_str()),
            (0, "{\"decision\":\"allow\"}\n"),
            "{fixture}"
        );
        assert!(!res.stdout.contains("block") && !res.stdout.contains("continue"));
    }
    assert_eq!(rp.live_binding_count(&run_id), 0);
}

#[test]
fn test_agy_pre_invocation_reinjection_stays_off_and_fails_closed() {
    let (rp, _) = setup_repo("reinject-off", &["--hosts", "agy"], &[]);
    let (_, run) = rp.ok_start(&[]);
    let cwd_str = run.path.to_string_lossy().into_owned();
    let transcript = rp.root.join("transcript.jsonl");
    fs::write(
        &transcript,
        "{\"stepType\":\"CHECKPOINT\"}\n{\"stepIdx\":4}\n",
    )
    .expect("write transcript");
    let mut data = agy_payload("pre_invocation", &[("CWD", &cwd_str)]);
    data["transcriptPath"] = json!(transcript.to_string_lossy());
    data["invocationNum"] = json!(5);
    let encoded = serde_json::to_vec(&data).unwrap();
    let token = "x".repeat(32);
    for extra in [&[][..], &[("AF_ATTEMPT_TOKEN", token.as_str())][..]] {
        let res = rp.hook_env("session-render", "agy", &encoded, &run.path, extra);
        assert_eq!(
            (res.code, res.stdout.as_str()),
            (0, "{}\n"),
            "{}",
            res.stderr
        );
    }
    assert!(
        !expect_json_out(&rp.hook("session-render", "agy", &encoded, &run.path))
            .to_string()
            .contains("injectSteps")
    );
    assert_eq!(
        capabilities_json(&rp.root, "agy")["inject_render"]["reinject_on"],
        json!([])
    );
    let group_keys: BTreeSet<String> = rp
        .agy_group()
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    assert_eq!(group_keys, BTreeSet::from(["PreToolUse".to_owned()]));
    let text = rp.agy_group().to_string();
    for event in [
        "PreInvocation",
        "PostInvocation",
        "SessionStart",
        "Stop",
        "PostToolUse",
    ] {
        assert!(!text.contains(event), "unexpected event {event}");
    }
}

#[test]
fn test_install_registers_one_named_group_untracked() {
    let (rp, res) = setup_repo("install-group", &["--hosts", "claude,agy"], &[]);
    assert!(
        res.stdout.contains("agy: trust this folder in agy"),
        "{}",
        res.stdout
    );
    let data: Value =
        serde_json::from_str(&fs::read_to_string(rp.leader.join(FILE)).unwrap()).unwrap();
    let top_keys: Vec<&str> = data
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(top_keys, vec![GROUP]);
    let group_keys: Vec<&str> = data[GROUP]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(group_keys, vec!["PreToolUse"]);
    let blocks = data[GROUP]["PreToolUse"].as_array().unwrap();
    assert_eq!(blocks.len(), 1);
    let block = &blocks[0];
    assert_eq!(block["matcher"], NAMES.join("|"));
    let matcher_parts: BTreeSet<&str> = block["matcher"].as_str().unwrap().split('|').collect();
    assert_eq!(matcher_parts, BTreeSet::from(NAMES));
    let binary_str = rp.binary.to_string_lossy().into_owned();
    let hooks = block["hooks"].as_array().unwrap();
    assert_eq!(hooks.len(), 2);
    assert_eq!(
        hooks[0],
        json!({
            "type": "command",
            "command": format!("{binary_str} hook guard-host-worktree --host agy"),
            "timeout": 20
        })
    );
    assert_eq!(
        hooks[1],
        json!({
            "type": "command",
            "command": format!("{binary_str} hook guard-protected-branch --host agy"),
            "timeout": 20
        })
    );
    let kit = rp.kit_json();
    assert_eq!(
        kit["hooks"],
        json!({"enabled": true, "hosts": ["claude", "agy"]})
    );
    assert_eq!(kit["host_registrations"]["agy"]["file"], FILE);
    let digest = kit["host_registrations"]["agy"]["digest"].as_str().unwrap();
    assert_eq!(digest.len(), 64);
    assert!(
        digest
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    );
    let mut hosts: Vec<&str> = kit["managed_hooks"]["guard-host-worktree"]["hosts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    hosts.sort();
    assert_eq!(hosts, vec!["agy", "claude"]);
    assert!(
        rp.exclude_lines()
            .contains(&"/.agents/hooks.json".to_owned())
    );
    assert_eq!(run_git(&rp.leader, &["status", "--porcelain"]).stdout, "");
    assert_eq!(run_git(&rp.leader, &["check-ignore", "-q", FILE]).code, 0);
    assert_eq!(run_git(&rp.leader, &["ls-files", "--", FILE]).stdout, "");
    let before = fs::read(rp.leader.join(FILE)).unwrap();
    let reinstall = run_bin(
        &af_bin(),
        &["install", "--hosts", "claude,agy"],
        &rp.leader,
        &rp.home,
        None,
        &[],
    );
    assert_eq!(reinstall.code, 0);
    assert_eq!(fs::read(rp.leader.join(FILE)).unwrap(), before);
    assert_eq!(
        rp.status(&[])["install"]["hook_integrity"],
        json!({"state": "ok"})
    );
    assert!(!rp.home.join(".gemini").exists());
}

#[test]
fn test_agy_declared_registered_events_are_exactly_the_installed_hooks() {
    let (rp, _) = setup_repo("decl-eq-reg", &["--hosts", "claude,agy"], &[]);
    let caps = capabilities_json(&rp.root, "agy");
    let map = BTreeMap::from([
        ("PreToolUse", "pre_tool"),
        ("PostToolUse", "post_tool"),
        ("Stop", "stop"),
        ("SessionStart", "session_start"),
    ]);
    let mut installed: Vec<&str> = rp
        .agy_group()
        .as_object()
        .unwrap()
        .keys()
        .map(|k| map[k.as_str()])
        .collect();
    installed.sort();
    let mut declared: Vec<&str> = caps["events"]["registered"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    declared.sort();
    assert_eq!(installed, declared);
    let group = rp.agy_group();
    let block = &group["PreToolUse"].as_array().unwrap()[0];
    assert_eq!(block["matcher"], caps["command_matcher"]);
}

#[test]
fn test_agy_group_merge_keeps_other_groups() {
    let (rp, _) = setup_repo("group-merge", &["--hosts", "claude"], &[]);
    let file = rp.leader.join(FILE);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let theirs = json!({
        "theirs": {
            "Stop": [{"hooks": [{"type": "command", "command": "echo mine"}]}],
            "PreToolUse": [{"matcher": "run_command", "hooks": [{"type": "command", "command": "echo also-mine"}]}]
        },
        "agent-flow": {
            "PreToolUse": [{"hooks": [{"type": "command", "command": "stale"}]}]
        }
    });
    fs::write(&file, serde_json::to_string(&theirs).unwrap()).unwrap();
    assert_eq!(
        run_bin(
            &af_bin(),
            &["install", "--hosts", "claude,agy"],
            &rp.leader,
            &rp.home,
            None,
            &[]
        )
        .code,
        0
    );
    let data: Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(data["theirs"], theirs["theirs"]);
    let cmds = rp.agy_commands();
    assert_eq!(cmds.len(), 2);
    assert!(cmds.iter().all(|c| c.contains(" hook ")));
    assert!(!fs::read_to_string(&file).unwrap().contains("stale"));
    let once = fs::read(&file).unwrap();
    assert_eq!(
        run_bin(
            &af_bin(),
            &["install", "--hosts", "claude,agy"],
            &rp.leader,
            &rp.home,
            None,
            &[]
        )
        .code,
        0
    );
    assert_eq!(fs::read(&file).unwrap(), once);
    let mut modified = data.clone();
    modified["theirs"]["PostToolUse"] =
        json!([{"hooks": [{"type": "command", "command": "echo more"}]}]);
    fs::write(&file, serde_json::to_string(&modified).unwrap()).unwrap();
    assert_eq!(
        rp.status(&[])["install"]["hook_integrity"],
        json!({"state": "ok"})
    );
    assert_eq!(
        run_bin(
            &af_bin(),
            &["install", "--hosts", "claude,agy", "--no-hooks"],
            &rp.leader,
            &rp.home,
            None,
            &[],
        )
        .code,
        0
    );
    let after: Value = serde_json::from_str(&fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(after, json!({"theirs": modified["theirs"]}));
}

#[test]
fn test_tracked_or_symlinked_agents_leaves_agy_unregistered() {
    let (tracked, res) = setup_repo(
        "tracked-agents",
        &["--hosts", "claude,agy"],
        &[(FILE, "{}\n")],
    );
    assert!(
        res.stdout
            .contains("degraded: agy — .agents/hooks.json is tracked by git"),
        "{}",
        res.stdout
    );
    assert_eq!(
        fs::read_to_string(tracked.leader.join(FILE)).unwrap(),
        "{}\n"
    );
    let kit = tracked.kit_json();
    assert_eq!(kit["hooks"]["hosts"], json!(["claude"]));
    let reg_keys: Vec<&str> = kit["host_registrations"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(reg_keys, vec!["claude"]);
    assert!(
        !tracked
            .exclude_lines()
            .contains(&"/.agents/hooks.json".to_owned())
    );

    let (linked, _) = setup_repo("linked-agents", &["--hosts", "claude"], &[]);
    let elsewhere = linked.root.join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    symlink(&elsewhere, linked.leader.join(".agents")).unwrap();
    let res2 = run_bin(
        &af_bin(),
        &["install", "--hosts", "claude,agy"],
        &linked.leader,
        &linked.home,
        None,
        &[],
    );
    assert_eq!(res2.code, 0);
    assert!(
        res2.stdout
            .contains("degraded: agy — .agents is a symlink or not a directory"),
        "{}",
        res2.stdout
    );
    assert!(fs::read_dir(&elsewhere).unwrap().next().is_none());
    assert_eq!(linked.kit_json()["hooks"]["hosts"], json!(["claude"]));

    let (broken, _) = setup_repo("broken-agents", &["--hosts", "claude"], &[]);
    fs::create_dir_all(broken.leader.join(".agents")).unwrap();
    fs::write(broken.leader.join(FILE), "not json").unwrap();
    let res3 = run_bin(
        &af_bin(),
        &["install", "--hosts", "claude,agy"],
        &broken.leader,
        &broken.home,
        None,
        &[],
    );
    assert_eq!(res3.code, 0);
    assert!(
        res3.stdout
            .contains("degraded: agy — .agents/hooks.json is not JSON"),
        "{}",
        res3.stdout
    );
    assert_eq!(
        fs::read_to_string(broken.leader.join(FILE)).unwrap(),
        "not json"
    );
}

#[test]
fn test_install_never_writes_agy_trust_or_home() {
    let tmp = TempDir::new("never-writes-home");
    let leader = tmp.path().join("leader");
    let home = tmp.path().join("home");
    fs::create_dir_all(&home).unwrap();
    init_git_repo(&leader, &[]);
    let settings = home.join(".gemini/antigravity-cli/settings.json");
    fs::create_dir_all(settings.parent().unwrap()).unwrap();
    fs::write(
        &settings,
        serde_json::to_string(&json!({
            "trustedWorkspaces": ["/somewhere"],
            "permissions": {"allow": []}
        }))
        .unwrap(),
    )
    .unwrap();
    let global_hooks = home.join(".gemini/config/hooks.json");
    fs::create_dir_all(global_hooks.parent().unwrap()).unwrap();
    fs::write(&global_hooks, "{}\n").unwrap();
    let before = tree_snapshot(&home);
    let res = run_bin(
        &af_bin(),
        &["install", "--hosts", "agy"],
        &leader,
        &home,
        None,
        &[],
    );
    assert_eq!(res.code, 0, "{}\n{}", res.stdout, res.stderr);
    assert_eq!(tree_snapshot(&home), before);
    assert!(
        res.stdout.contains("trust this folder in agy"),
        "{}",
        res.stdout
    );
    let common_out = run_git(&leader, &["rev-parse", "--git-common-dir"]);
    let common = leader.join(common_out.stdout.trim());
    for path in [leader.join(FILE), common.join("agent-flow/kit/kit.json")] {
        let text = fs::read_to_string(&path).unwrap();
        assert!(
            !text.contains("trustedWorkspaces") && !text.contains("trust_level"),
            "{path:?}"
        );
    }
    let excludes = fs::read_to_string(common.join("info/exclude")).unwrap();
    assert!(excludes.lines().any(|l| l == "/.agents/hooks.json"));
}

#[test]
fn test_no_source_reads_or_writes_agy_trust_or_settings() {
    let root = repo_root();
    let self_test = root.join("crates/af-cli/tests/agy_host.rs");
    let sources = walk_files(&root.join("crates"), &|p| {
        p.extension().and_then(|e| e.to_str()) == Some("rs") && p != self_test
    });
    assert!(!sources.is_empty());
    for needle in ["trustedWorkspaces", "trusted_workspaces", "gemini/config"] {
        let hits: Vec<String> = sources
            .iter()
            .filter(|p| fs::read_to_string(p).unwrap().contains(needle))
            .map(|p| {
                p.strip_prefix(&root)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert!(
            hits.is_empty(),
            "forbidden needle {needle} found in {hits:?}"
        );
    }
    let agy_state: Vec<String> = sources
        .iter()
        .filter(|p| fs::read_to_string(p).unwrap().contains("antigravity-cli"))
        .map(|p| {
            p.strip_prefix(&root)
                .unwrap()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert_eq!(agy_state, vec!["crates/af-sandbox/src/protect.rs"]);
    let protect_src = fs::read_to_string(root.join("crates/af-sandbox/src/protect.rs")).unwrap();
    let prod_protect = protect_src.split("#[cfg(test)]").next().unwrap();
    for forbidden_io in [
        "fs::read_to_string(",
        "fs::write(",
        "File::open(",
        "File::create(",
    ] {
        assert!(!prod_protect.contains(forbidden_io), "{forbidden_io}");
    }
    let bad_reads: Vec<&str> = prod_protect
        .lines()
        .map(str::trim)
        .filter(|line| line.contains("fs::read(") && !line.contains("/proc/self/"))
        .collect();
    assert!(bad_reads.is_empty(), "{bad_reads:?}");

    let mut gemini: Vec<String> = sources
        .iter()
        .filter(|p| fs::read_to_string(p).unwrap().contains("\".gemini\""))
        .map(|p| {
            p.strip_prefix(&root)
                .unwrap()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    gemini.sort();
    assert_eq!(
        gemini,
        vec![
            "crates/af-boundary/src/comment.rs",
            "crates/af-sandbox/src/protect.rs",
        ]
    );
}

#[test]
fn test_agy_registration_tampering_is_an_integrity_violation() {
    let (rp, _) = setup_repo("tamper", &["--hosts", "claude,agy"], &[]);
    assert_eq!(
        rp.status(&[])["install"]["hook_integrity"],
        json!({"state": "ok"})
    );
    let path = rp.leader.join(FILE);
    let mut data: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    let orig_cmd = data[GROUP]["PreToolUse"][0]["hooks"][0]["command"]
        .as_str()
        .unwrap()
        .to_owned();
    data[GROUP]["PreToolUse"][0]["hooks"][0]["command"] = json!(format!("{orig_cmd} --extra"));
    fs::write(&path, serde_json::to_string(&data).unwrap()).unwrap();
    let integrity = rp.status(&[])["install"]["hook_integrity"].clone();
    assert_eq!(integrity["state"], "failed");
    assert!(
        integrity["detail"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d.as_str().unwrap().contains(FILE))
    );

    data[GROUP]["PreToolUse"][0]["matcher"] = json!(".*");
    data[GROUP]["PreToolUse"][0]["hooks"][0]["command"] = json!(orig_cmd);
    fs::write(&path, serde_json::to_string(&data).unwrap()).unwrap();
    assert_eq!(
        rp.status(&[])["install"]["hook_integrity"]["state"],
        "failed"
    );

    fs::remove_file(&path).unwrap();
    let integrity2 = rp.status(&[])["install"]["hook_integrity"].clone();
    assert_eq!(integrity2["state"], "failed");
    assert!(
        integrity2["detail"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d.as_str().unwrap().contains(FILE))
    );
    assert_eq!(rp.af(&["status"]).code, 0);

    assert_eq!(
        run_bin(
            &af_bin(),
            &["install", "--hosts", "claude,agy"],
            &rp.leader,
            &rp.home,
            None,
            &[]
        )
        .code,
        0
    );
    assert_eq!(
        rp.status(&[])["install"]["hook_integrity"],
        json!({"state": "ok"})
    );
}

#[test]
fn test_uninstall_removes_only_the_agent_flow_group() {
    let (shared, _) = setup_repo("uninstall-shared", &["--hosts", "claude"], &[]);
    let file = shared.leader.join(FILE);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let theirs = json!({
        "theirs": {"Stop": [{"hooks": [{"type": "command", "command": "echo mine"}]}]}
    });
    fs::write(&file, serde_json::to_string(&theirs).unwrap()).unwrap();
    assert_eq!(
        run_bin(
            &af_bin(),
            &["install", "--hosts", "claude,agy"],
            &shared.leader,
            &shared.home,
            None,
            &[],
        )
        .code,
        0
    );
    assert!(
        serde_json::from_str::<Value>(&fs::read_to_string(&file).unwrap())
            .unwrap()
            .get(GROUP)
            .is_some()
    );
    let gone = run_bin(
        &af_bin(),
        &["uninstall"],
        &shared.leader,
        &shared.home,
        None,
        &[],
    );
    assert_eq!(gone.code, 0, "{}\n{}", gone.stdout, gone.stderr);
    assert_eq!(
        serde_json::from_str::<Value>(&fs::read_to_string(&file).unwrap()).unwrap(),
        theirs
    );
    assert!(
        !shared
            .exclude_lines()
            .contains(&"/.agents/hooks.json".to_owned())
    );

    let (alone, _) = setup_repo("uninstall-alone", &["--hosts", "claude,agy"], &[]);
    assert!(alone.leader.join(FILE).is_file());
    let gone2 = run_bin(
        &af_bin(),
        &["uninstall"],
        &alone.leader,
        &alone.home,
        None,
        &[],
    );
    assert_eq!(gone2.code, 0, "{}\n{}", gone2.stdout, gone2.stderr);
    assert!(!alone.leader.join(FILE).exists());
    assert!(!alone.leader.join(".agents").exists());
    assert_eq!(
        run_git(&alone.leader, &["status", "--porcelain", "--", ".agents"]).stdout,
        ""
    );
}

#[test]
fn test_registered_agy_command_blocks_a_leader_write_as_the_host_runs_it() {
    let (rp, _) = setup_repo("host-exec-cmd", &["--hosts", "agy"], &[]);
    let (_, run) = rp.ok_start(&[]);
    let group = rp.agy_group();
    let block = &group["PreToolUse"].as_array().unwrap()[0];
    assert_eq!(block["matcher"], NAMES.join("|"));
    let mut by_name = BTreeMap::new();
    for h in block["hooks"].as_array().unwrap() {
        let cmd = h["command"].as_str().unwrap().to_owned();
        let parts: Vec<&str> = cmd.split_whitespace().collect();
        by_name.insert(parts[2].to_owned(), cmd);
    }
    let keys: BTreeSet<&str> = by_name.keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        BTreeSet::from(["guard-host-worktree", "guard-protected-branch"])
    );
    let cwd_str = run.path.to_string_lossy().into_owned();
    let fire = |name: &str, fixture: &str, extra: &[(&str, &str)]| -> Value {
        let mut overrides = vec![("CWD", cwd_str.as_str())];
        overrides.extend_from_slice(extra);
        let data = agy_payload(fixture, &overrides);
        let res = run_bin(
            Path::new("/bin/sh"),
            &["-c", &by_name[name]],
            &run.path,
            &rp.home,
            Some(&serde_json::to_vec(&data).unwrap()),
            &[],
        );
        assert_eq!(res.code, 0, "{}", res.stderr);
        serde_json::from_str(&res.stdout).expect("parse sh stdout")
    };
    let leader_readme = format!("{}/README.md", rp.leader.display());
    assert_eq!(
        fire(
            "guard-host-worktree",
            "pre_tool_use_write_file",
            &[("PATH", &leader_readme)]
        )["decision"],
        "deny"
    );
    assert_eq!(
        fire(
            "guard-host-worktree",
            "pre_tool_use_run_command",
            &[("COMMAND", "git status")]
        ),
        json!({"decision": "allow"})
    );
    assert_eq!(
        fire(
            "guard-protected-branch",
            "pre_tool_use_run_command",
            &[("COMMAND", "git status")]
        ),
        json!({"decision": "allow"})
    );
}

#[test]
fn test_start_records_agy_as_a_degraded_session_host() {
    let (rp, _) = setup_repo("start-compat", &["--hosts", "agy"], &[]);
    let (_, run) = rp.ok_start(&[]);
    let records = rp.ledger_records(&run.run);
    let created = records
        .iter()
        .find(|r| r["type"] == "run.created")
        .expect("run.created");
    let compat = &created["payload"]["host_compat"];
    assert_eq!(compat["host"], "agy");
    assert_eq!(compat["registered"], true);
    assert_eq!(compat["roles"], json!(["session"]));
    assert_eq!(compat["grade"], "degraded");
    assert!(compat["last_verified_version"].is_null());
}

#[test]
fn test_agy_session_has_no_binding_and_usage_is_unobserved() {
    let (rp, _) = setup_repo("no-bind-usage", &["--hosts", "agy"], &[]);
    let (_, run) = rp.ok_start(&[]);
    let cwd_str = run.path.to_string_lossy().into_owned();
    let cmd = format!("af continue --worktree {}", run.ws);
    let data = agy_payload("post_tool_use", &[("CWD", &cwd_str), ("COMMAND", &cmd)]);
    assert_eq!(
        normalize_json(&rp.root, "agy", &data)["session_id"],
        SESSION
    );
    assert_eq!(
        expect_json_out(&rp.hook(
            "bind-host-worktree",
            "agy",
            &serde_json::to_vec(&data).unwrap(),
            &run.path,
        )),
        json!({})
    );
    assert_eq!(rp.live_binding_count(&run.run), 0);

    let transcript = rp.root.join("transcript.jsonl");
    fs::write(&transcript, "{\"usage\":{\"input_tokens\":9}}\n").unwrap();
    let res = run_bin(
        &af_bin(),
        &[
            "host",
            "transcript",
            "--host",
            "agy",
            "--transcript",
            transcript.to_str().unwrap(),
            "--since",
            "2026-12-01T00:00:00Z",
            "--until",
            "2026-12-02T00:00:00Z",
        ],
        &rp.root,
        &rp.root,
        None,
        &[],
    );
    assert_eq!(res.code, 0, "{}", res.stderr);
    let view: Value = serde_json::from_str(&res.stdout).unwrap();
    assert_eq!(view["usage"]["status"], "unobserved");
    assert!(view["usage"]["usd"].is_null());
    assert!(view["usage"]["input_tokens"].is_null());
}

#[test]
fn test_doctor_says_agy_trust_is_not_read_and_warns_about_codex_skill_copies() {
    let (rp, _) = setup_repo("doctor-agy", &["--hosts", "agy"], &[]);
    let before = tree_snapshot(&rp.root);
    let res = run_bin(&af_bin(), &["doctor"], &rp.leader, &rp.home, None, &[]);
    assert_eq!(tree_snapshot(&rp.root), before);
    let doc: Value = serde_json::from_str(&res.stdout).unwrap();
    let checks = doc["doctor"]["checks"].as_array().unwrap();
    let trust: Vec<&Value> = checks.iter().filter(|c| c["id"] == "host.trust").collect();
    assert_eq!(trust.len(), 1);
    assert_eq!(trust[0]["subject"], "agy");
    assert_eq!(trust[0]["severity"], "info");
    assert!(
        trust[0]["message"]
            .as_str()
            .unwrap()
            .contains("neither reads nor writes agy's trust")
    );
    assert!(!checks.iter().any(|c| c["id"] == "host.registration"));
    assert!(!checks.iter().any(|c| {
        c["message"]
            .as_str()
            .unwrap_or("")
            .contains("skill_export_visible_to")
    }));

    let (both, _) = setup_repo("doctor-both", &["--hosts", "codex,agy"], &[]);
    fs::create_dir_all(both.leader.join(".agents/skills")).unwrap();
    let res2 = run_bin(&af_bin(), &["doctor"], &both.leader, &both.home, None, &[]);
    let doc2: Value = serde_json::from_str(&res2.stdout).unwrap();
    let warns: Vec<&Value> = doc2["doctor"]["checks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| {
            c["message"]
                .as_str()
                .unwrap_or("")
                .contains("skill_export_visible_to: agy")
        })
        .collect();
    assert_eq!(warns.len(), 1);
    assert_eq!(warns[0]["severity"], "warning");
    let reinstalled = run_bin(
        &af_bin(),
        &["install", "--hosts", "codex,agy"],
        &both.leader,
        &both.home,
        None,
        &[],
    );
    assert_eq!(reinstalled.code, 0);
    assert!(reinstalled.stdout.contains("skill_export_visible_to: agy"));
    assert!(both.leader.join(FILE).is_file());
}

#[test]
fn test_agy_conformance_row_is_unmeasured_and_degraded() {
    let tmp = TempDir::new("conf-row");
    let row = load_conformance_asset()["hosts"]["agy"].clone();
    assert_eq!(row["measured"], false);
    assert!(row["last_verified_version"].is_null());
    assert_eq!(row["measurements"], json!([]));
    let checks = row["checks"].as_object().unwrap();
    let expected_cids: BTreeSet<String> = (1..=24).map(|i| format!("C{i:02}")).collect();
    let actual_cids: BTreeSet<String> = checks.keys().cloned().collect();
    assert_eq!(actual_cids, expected_cids);
    assert!(checks.values().all(|c| c["lh"] == "unmeasured"));
    assert_eq!(
        row["grades"],
        json!({"session": "degraded", "worker": "unsupported", "reviewer": "unsupported"})
    );
    let cat = load_catalog()["checks"].clone();
    assert_eq!(cat["C05"]["hosts"]["agy"]["expect"], "degraded");
    assert_eq!(cat["C11"]["hosts"]["agy"]["expect"], "none");
    assert_eq!(cat["C20"]["hosts"]["agy"]["expect"], "degraded");
    assert_eq!(cat["C11"]["hosts"]["agy"]["ld"], "not_applicable");
    for cid in ["C22", "C23", "C24"] {
        let cells = cat[cid]["hosts"].as_object().unwrap();
        assert_eq!(cells["agy"]["lh"], "unmeasured");
        for (h, c) in cells {
            if h != "agy" {
                assert_eq!(c["ld"], "not_applicable", "{cid}/{h}");
            }
        }
    }
    assert_eq!(cat["C15"]["hosts"]["agy"]["ld"], "deferred");
    assert_eq!(cat["C16"]["hosts"]["agy"]["ld"], "deferred");
    let caps = capabilities_json(tmp.path(), "agy");
    assert_eq!(derive_grades(&row, &caps), row["grades"]);
}

#[test]
fn test_agy_completion_path_is_host_independent() {
    let (plain, _) = setup_repo("complete-plain", &["--hosts", "none"], &[]);
    let (agy, _) = setup_repo("complete-agy", &["--hosts", "agy"], &[]);
    let mut key_sets = Vec::new();
    let mut agy_integrity = None;
    for (idx, rp) in [&plain, &agy].into_iter().enumerate() {
        let (_, run) = rp.ok_start(&[]);
        let report = rp.status(&["--run", &run.run]);
        let mut keys: Vec<String> = report.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        key_sets.push(keys);
        if idx == 1 {
            agy_integrity = report
                .get("install")
                .and_then(|i| i.get("hook_integrity"))
                .and_then(|h| h.get("state"))
                .and_then(Value::as_str)
                .map(ToOwned::to_owned);
        }
    }
    assert_eq!(key_sets[0], key_sets[1]);
    assert!(matches!(agy_integrity.as_deref(), None | Some("ok")));
}

#[test]
fn test_supported_hosts_share_uniform_diagnostics_and_parity_contract() {
    let tmp_caps = TempDir::new("parity-caps");
    let asset = load_conformance_asset();
    let expected_cids: BTreeSet<String> = (1..=24).map(|i| format!("C{i:02}")).collect();
    let mut row_key_sets: Vec<Vec<String>> = Vec::new();

    for managed in ManagedHost::ALL {
        let host = managed.name();
        let (pre_fixture, stop_fixture, expected_fallback, expected_block_rc, protected_dir) =
            match managed {
                ManagedHost::Claude => (
                    "claude/pre_tool_use_bash.json",
                    "claude/stop.json",
                    "",
                    2,
                    ".claude",
                ),
                ManagedHost::Codex => (
                    "codex/pre_tool_use_bash.json",
                    "codex/stop.json",
                    "",
                    2,
                    ".codex",
                ),
                ManagedHost::Agy => (
                    "agy/pre_tool_use_run_command.json",
                    "agy/stop.json",
                    "{\"decision\":\"allow\"}\n",
                    0,
                    ".gemini",
                ),
            };

        assert!(
            HOST_CONFIG_NAMES.contains(&protected_dir),
            "{host} protected config dir {protected_dir} must be in HOST_CONFIG_NAMES"
        );

        let caps = capabilities_json(tmp_caps.path(), host);
        assert_eq!(caps["roles"]["session"]["available"], true, "{host}");
        assert!(
            !caps["registration"].as_array().unwrap().is_empty(),
            "{host}"
        );
        assert!(
            caps["events"]["registered"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v == "pre_tool"),
            "{host}"
        );
        let actual_cids: BTreeSet<String> = asset["hosts"][host]["checks"]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        assert_eq!(actual_cids, expected_cids, "{host}");

        let (rp, _) = setup_repo(&format!("parity-{host}"), &["--hosts", host], &[]);
        let (_, run) = rp.ok_start(&[]);

        let bad = rp.hook("guard-host-worktree", host, b"{not json", &rp.leader);
        assert_eq!(
            (bad.code, bad.stdout.as_str()),
            (0, expected_fallback),
            "{host}: {}",
            bad.stderr
        );

        let leader_str = rp.leader.to_string_lossy().into_owned();
        let home_str = rp.home.to_string_lossy().into_owned();
        let rm_leader = format!("rm -rf {leader_str}");
        let leader_readme = format!("{leader_str}/README.md");
        let block_payload = load_fixture_payload(
            pre_fixture,
            &[
                ("SESSION", SESSION),
                ("HOME", &home_str),
                ("CWD", &leader_str),
                ("COMMAND", &rm_leader),
                ("PATH", &leader_readme),
            ],
        );
        let blocked = rp.hook(
            "guard-host-worktree",
            host,
            &serde_json::to_vec(&block_payload).unwrap(),
            &rp.leader,
        );
        assert_eq!(
            blocked.code, expected_block_rc,
            "{host}: stdout={} stderr={}",
            blocked.stdout, blocked.stderr
        );

        let stop_payload = load_fixture_payload(
            stop_fixture,
            &[
                ("SESSION", SESSION),
                ("HOME", &home_str),
                ("CWD", &leader_str),
            ],
        );
        let stopped = rp.hook(
            "stop-gate",
            host,
            &serde_json::to_vec(&stop_payload).unwrap(),
            &rp.leader,
        );
        assert_eq!(
            stopped.code, 0,
            "{host} stop-gate failed: {}",
            stopped.stderr
        );

        let deadline = Instant::now() + Duration::from_secs(20);
        let mut shown = Value::Null;
        let mut err_ev: Option<Value> = None;
        let mut blk_ev: Option<Value> = None;
        while Instant::now() < deadline && (err_ev.is_none() || blk_ev.is_none()) {
            let diag_res = rp.af(&["status", "--diagnostics", "--run", &run.run]);
            assert_eq!(diag_res.code, 0, "{host}: {}", diag_res.stderr);
            shown = serde_json::from_str::<Value>(&diag_res.stdout).unwrap()["diagnostics"].clone();
            let listed: Vec<&Value> = shown["streams"]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|s| s["listed"].as_array().unwrap().iter())
                .collect();
            err_ev = listed
                .iter()
                .rev()
                .find(|e| {
                    e["verdict_category"] == "hook_error"
                        && e["reason_code"] == "invalid_payload_json"
                })
                .map(|v| (*v).clone());
            blk_ev = listed
                .iter()
                .rev()
                .find(|e| e["reason_code"] == "guard_host_worktree_blocked")
                .map(|v| (*v).clone());
            if err_ev.is_none() || blk_ev.is_none() {
                thread::sleep(Duration::from_millis(150));
            }
        }
        let err_ev =
            err_ev.unwrap_or_else(|| panic!("{host}: missing invalid_payload_json in {shown}"));
        let blk_ev = blk_ev
            .unwrap_or_else(|| panic!("{host}: missing guard_host_worktree_blocked in {shown}"));
        assert_eq!(err_ev["outcome"], "Allow", "{host}");
        assert_eq!(err_ev["exit_code"], 0, "{host}");
        assert_eq!(blk_ev["outcome"], "Block", "{host}");
        assert_eq!(blk_ev["exit_code"], expected_block_rc, "{host}");
        assert!(
            !shown.to_string().contains(SESSION),
            "{host} leaked session id"
        );

        let diag_root = rp.common.join("agent-flow/diagnostics");
        let raw_events: Vec<Value> = walk_files(&diag_root, &|p| {
            p.extension().and_then(|e| e.to_str()) == Some("jsonl")
        })
        .into_iter()
        .flat_map(|p| {
            fs::read_to_string(p)
                .unwrap()
                .lines()
                .filter(|l| !l.trim().is_empty())
                .map(|l| serde_json::from_str::<Value>(l).unwrap())
                .collect::<Vec<_>>()
        })
        .collect();
        for reason in ["invalid_payload_json", "guard_host_worktree_blocked"] {
            let matched = raw_events
                .iter()
                .rev()
                .find(|e| e["reason_code"] == reason)
                .unwrap_or_else(|| panic!("{host}: missing raw {reason}"));
            assert_eq!(matched["runtime"]["host_kind"], host, "{host}/{reason}");
        }

        let before_store = tree_snapshot(&diag_root);
        let status_body = rp.status(&["--run", &run.run]);
        let run_row = status_body["runs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["run"] == run.run)
            .expect("run row");
        let mut keys: Vec<String> = run_row["hook_diagnostics"]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect();
        keys.sort();
        row_key_sets.push(keys);
        assert_eq!(
            rp.af(&["status", "--diagnostics", "--run", &run.run]).code,
            0
        );
        assert_eq!(
            tree_snapshot(&diag_root),
            before_store,
            "{host} diagnostics write"
        );
    }

    assert_eq!(row_key_sets.len(), 3);
    assert_eq!(row_key_sets[0], row_key_sets[1]);
    assert_eq!(row_key_sets[1], row_key_sets[2]);
}
