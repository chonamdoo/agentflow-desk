use std::collections::BTreeMap;
use std::fs;
#[cfg(feature = "test-seams")]
use std::io::Read;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        let base = fs::canonicalize(std::env::temp_dir()).unwrap_or_else(|_| std::env::temp_dir());
        let dir = base.join(format!(
            "af-diag-e2e-{prefix}-{}-{}",
            std::process::id(),
            unique_tag()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let diag = self.0.join("leader/.git/agent-flow/diagnostics");
        restore_tree_perms(&diag);
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(unix)]
fn restore_tree_perms(root: &Path) {
    if fs::symlink_metadata(root).is_err() {
        return;
    }
    let _ = fs::set_permissions(root, fs::Permissions::from_mode(0o700));
}

fn unique_tag() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64)
}

fn af_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_af"))
}

struct CmdOutput {
    code: i32,
    stdout: String,
    stderr: String,
}

fn clean_path() -> String {
    std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".to_owned())
}

fn run_cmd(
    bin: &Path,
    args: &[&str],
    cwd: &Path,
    home: &Path,
    stdin_bytes: Option<&[u8]>,
    extra_env: &[(&str, &str)],
) -> CmdOutput {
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
    let mut child = cmd.spawn().unwrap();
    if let Some(bytes) = stdin_bytes {
        let mut sin = child.stdin.take().unwrap();
        sin.write_all(bytes).unwrap();
    }
    let out = child.wait_with_output().unwrap();
    CmdOutput {
        code: out.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

fn git(cwd: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

struct Harness {
    _tmp: TempDir,
    root: PathBuf,
    home: PathBuf,
    leader: PathBuf,
    common: PathBuf,
    installed: PathBuf,
}

fn stage_kit_when_probe_unsupported(leader: &Path, common: &Path, origin: &Path) {
    let kit_dir = common.join("agent-flow/kit");
    let bin_dir = kit_dir.join("bin");
    fs::create_dir_all(&bin_dir).unwrap();
    let installed = bin_dir.join("af");
    let origin_bytes = fs::read(origin).unwrap();
    fs::write(&installed, &origin_bytes).unwrap();
    fs::set_permissions(&installed, fs::Permissions::from_mode(0o755)).unwrap();
    std::os::unix::fs::symlink("af", bin_dir.join("afx")).unwrap();

    fs::create_dir_all(leader.join(".agent-flow/bin")).unwrap();
    for name in ["af", "afx", "agent-flow"] {
        std::os::unix::fs::symlink(&installed, leader.join(".agent-flow/bin").join(name)).unwrap();
    }

    let mut files = BTreeMap::new();
    let mut skill_names = Vec::new();
    let mut pins = Map::new();
    for path in af_install::asset_paths() {
        let bytes = af_install::asset_bytes(&path).unwrap();
        let digest = af_core::ledger::sha256_hex(bytes);
        if path == "pricing.json" || path.starts_with("schemas/") {
            pins.insert(path.clone(), Value::String(digest.clone()));
        }
        if let Some(rest) = path.strip_prefix("skills/")
            && let Some(first) = rest.split('/').next()
            && !skill_names.contains(&first.to_owned())
        {
            skill_names.push(first.to_owned());
        }
        let keep = path.starts_with("skills/")
            || path.starts_with("templates/")
            || path == "profiles/base.yaml";
        if keep {
            let rel = format!(".agent-flow/{path}");
            let dst = leader.join(&rel);
            fs::create_dir_all(dst.parent().unwrap()).unwrap();
            fs::write(&dst, bytes).unwrap();
            files.insert(rel, digest);
        }
    }

    let index = af_install::skills::build(leader, &skill_names);
    fs::write(
        leader.join(".agent-flow/skills/index.json"),
        serde_json::to_vec(&index).unwrap(),
    )
    .unwrap();

    fs::create_dir_all(leader.join(".claude")).unwrap();
    let claude_val = af_install::claude::merge(None, &installed, true).unwrap();
    fs::write(
        leader.join(".claude/settings.local.json"),
        serde_json::to_vec_pretty(&claude_val).unwrap(),
    )
    .unwrap();
    fs::create_dir_all(leader.join(".claude/skills")).unwrap();
    std::os::unix::fs::symlink(
        "../../.agent-flow/skills/agent-flow",
        leader.join(".claude/skills/agent-flow"),
    )
    .unwrap();

    let proj = af_install::claude::expected_projection(&installed, true);
    let claude_digest = af_install::claude::projection_digest(&proj);
    let mut regs = Map::new();
    regs.insert(
        "claude".into(),
        json!({"file": ".claude/settings.local.json", "digest": claude_digest}),
    );

    fs::create_dir_all(leader.join(".git/info")).unwrap();
    let exclude = af_install::exclude::rewrite(b"", &["/.claude/"]).unwrap();
    fs::write(leader.join(".git/info/exclude"), exclude).unwrap();
    fs::write(
        common.join("agent-flow/gitconfig"),
        af_install::install::GITCONFIG,
    )
    .unwrap();

    let receipt = af_install::records::Receipt {
        generation: 1,
        files,
        notified: BTreeMap::new(),
    };
    fs::write(
        kit_dir.join("kit-assets.json"),
        serde_json::to_vec(&receipt.to_value()).unwrap(),
    )
    .unwrap();

    let excluded = af_install::toolchain::Excluded { roots: Vec::new() };
    let path_str = clean_path();
    let tools = af_install::toolchain::probe(
        &af_install::toolchain::TOOLCHAIN,
        Some(&path_str),
        &BTreeMap::new(),
        &excluded,
    )
    .unwrap();
    let providers = af_install::toolchain::probe(
        &af_install::toolchain::PROVIDERS,
        Some(&path_str),
        &BTreeMap::new(),
        &excluded,
    )
    .unwrap();

    let origin_digest = af_core::ledger::sha256_hex(&origin_bytes);
    let record = json!({
        "schema": af_install::kitjson::SCHEMA,
        "generation": 1,
        "kit": {
            "name": "agent-flow",
            "version": env!("CARGO_PKG_VERSION"),
            "target": af_install::install::target_triple(),
            "artifact_digest": origin_digest,
            "capabilities": ["afdesk/1"],
            "build": af_install::install::build_provenance(),
        },
        "kit_origin": {
            "kind": af_install::kitjson::origin_kind(origin),
            "path": origin.to_string_lossy(),
            "version": env!("CARGO_PKG_VERSION"),
            "sha256": origin_digest,
        },
        "root": {"leader": leader.to_string_lossy(), "common_dir": common.to_string_lossy()},
        "installed_at": "2026-11-22T00:00:00Z",
        "updated_at": "2026-11-22T00:00:00Z",
        "profile": {"selected": Value::Null, "selected_by": "none", "installed": []},
        "hooks": {"enabled": true, "hosts": ["claude"]},
        "managed_hooks": af_install::claude::managed_hooks_record(true),
        "host_registrations": Value::Object(regs),
        "binary": {
            "path": installed.to_string_lossy(),
            "sha256": origin_digest,
            "size": origin_bytes.len(),
            "links": [leader.join(".agent-flow/bin/af").to_string_lossy(), leader.join(".agent-flow/bin/agent-flow").to_string_lossy()],
        },
        "git_config_global_digest": af_core::ledger::sha256_hex(af_install::install::GITCONFIG.as_bytes()),
        "toolchain": tools,
        "providers": providers,
        "asset_pins": Value::Object(pins),
        "root_context": "opt-in",
    });
    let record_bytes = serde_json::to_vec(&record).unwrap();
    af_install::kitjson::KitRecord::parse(&record_bytes).unwrap();
    fs::write(kit_dir.join("kit.json"), record_bytes).unwrap();
}

impl Harness {
    fn new(prefix: &str) -> Self {
        let tmp = TempDir::new(prefix);
        let root = tmp.path().to_path_buf();
        let home = root.join("home");
        let leader = root.join("leader");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&leader).unwrap();
        git(&leader, &["init", "-q", "-b", "main"]);
        git(&leader, &["config", "user.name", "tester"]);
        git(&leader, &["config", "user.email", "tester@example.com"]);
        fs::write(leader.join("README.md"), "base\n").unwrap();
        git(&leader, &["add", "README.md"]);
        git(&leader, &["commit", "-q", "-m", "init"]);

        let origin = af_bin();
        let common = leader.join(".git");
        let inst = run_cmd(&origin, &["install"], &leader, &home, None, &[]);
        if inst.code != 0 {
            assert!(
                cfg!(not(target_os = "linux")) && inst.stderr.contains("the probe exited"),
                "install failed: {}{}",
                inst.stdout,
                inst.stderr
            );
            stage_kit_when_probe_unsupported(&leader, &common, &origin);
        }

        let installed = common.join("agent-flow/kit/bin/af");
        Self {
            _tmp: tmp,
            root,
            home,
            leader,
            common,
            installed,
        }
    }

    fn af(&self, args: &[&str], cwd: &Path, extra_env: &[(&str, &str)]) -> CmdOutput {
        run_cmd(&self.installed, args, cwd, &self.home, None, extra_env)
    }

    fn hook(
        &self,
        name: &str,
        host_flag: Option<&str>,
        payload: &Value,
        cwd: &Path,
        extra_env: &[(&str, &str)],
    ) -> CmdOutput {
        let mut args = vec!["hook", name];
        if let Some(h) = host_flag {
            args.push("--host");
            args.push(h);
        }
        let body = serde_json::to_vec(payload).unwrap();
        run_cmd(
            &self.installed,
            &args,
            cwd,
            &self.home,
            Some(&body),
            extra_env,
        )
    }

    fn setup_work_render(&self) -> (String, PathBuf) {
        let spec_path = self.root.join("spec.md");
        fs::write(&spec_path, "- S1: the change works (verify: manual)\n").unwrap();
        let spec_arg = spec_path.to_str().unwrap();
        let st = self.af(
            &["start", "--composition", "core-stage1", "--spec", spec_arg],
            &self.leader,
            &[],
        );
        assert_eq!(st.code, 0, "start failed: {}{}", st.stdout, st.stderr);
        let first_line = st.stdout.lines().next().unwrap();
        let body: Value = serde_json::from_str(first_line).unwrap();
        let run = body["run"].as_str().unwrap().to_owned();
        let ws = PathBuf::from(body["ws"]["path"].as_str().unwrap());

        if ws.join(".agent-flow/spec.md").is_file() {
            git(&ws, &["add", "-f", "--", ".agent-flow/spec.md"]);
            git(
                &ws,
                &[
                    "-c",
                    "user.name=w",
                    "-c",
                    "user.email=w@e",
                    "commit",
                    "-q",
                    "-m",
                    "spec",
                ],
            );
        }

        let c1 = self.af(&["continue", "--run", &run], &self.leader, &[]);
        assert_eq!(c1.code, 0, "continue 1 failed: {}{}", c1.stdout, c1.stderr);

        let plan_path = self.root.join("plan.json");
        let plan = json!({
            "schema": 1,
            "spec_rev": 1,
            "tasks": [{
                "task_id": "t1",
                "title": "the work",
                "criteria": ["S1"],
                "write_scope": ["**"]
            }]
        });
        fs::write(&plan_path, serde_json::to_vec(&plan).unwrap()).unwrap();
        let ps = self.af(
            &["plan", "submit", plan_path.to_str().unwrap(), "--run", &run],
            &self.leader,
            &[],
        );
        assert_eq!(ps.code, 0, "plan submit failed: {}{}", ps.stdout, ps.stderr);

        let c2 = self.af(&["continue", "--run", &run], &self.leader, &[]);
        assert_eq!(c2.code, 0, "continue 2 failed: {}{}", c2.stdout, c2.stderr);
        let rep: Value = serde_json::from_str(c2.stdout.lines().next().unwrap()).unwrap();
        assert_eq!(rep["decision"]["decision"], "render");
        (run, ws)
    }
}

fn post_bash(
    command: &str,
    cwd: &Path,
    session: &str,
    stdout: &str,
    agent_id: Option<&str>,
) -> Value {
    let mut payload = json!({
        "hook_event_name": "PostToolUse",
        "tool_name": "Bash",
        "session_id": session,
        "cwd": cwd.to_string_lossy(),
        "tool_use_id": "toolu_1",
        "tool_input": {"command": command},
        "tool_response": {"stdout": stdout, "stderr": "", "interrupted": false, "isImage": false}
    });
    if let Some(aid) = agent_id {
        payload["agent_id"] = json!(aid);
    }
    payload
}

fn read_diag_jsonl(path: PathBuf) -> Vec<Value> {
    let Ok(bytes) = fs::read(path) else {
        return Vec::new();
    };
    bytes
        .split(|b| *b == b'\n')
        .filter(|l| !l.is_empty())
        .filter_map(|l| serde_json::from_slice::<Value>(l).ok())
        .collect()
}

fn read_run_diag_events(common: &Path, run: &str) -> Vec<Value> {
    read_diag_jsonl(
        common
            .join("agent-flow/diagnostics/runs")
            .join(run)
            .join("events.jsonl"),
    )
}

fn wait_for_unassociated_predicate(common: &Path, pred: impl Fn(&[Value]) -> bool) -> Vec<Value> {
    let path = common.join("agent-flow/diagnostics/unassociated.jsonl");
    let dl = Instant::now() + Duration::from_secs(5);
    loop {
        let events = read_diag_jsonl(path.clone());
        if pred(&events) {
            return events;
        }
        assert!(
            Instant::now() < dl,
            "timed out waiting for unassociated diagnostics; saw: {events:?}"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

fn wait_for_diag_predicate(
    common: &Path,
    run: &str,
    pred: impl Fn(&[Value]) -> bool,
) -> Vec<Value> {
    let dl = Instant::now() + Duration::from_secs(5);
    loop {
        let events = read_run_diag_events(common, run);
        if pred(&events) {
            return events;
        }
        assert!(
            Instant::now() < dl,
            "timed out waiting for diagnostics on {run}; saw: {events:?}"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

fn verify_pure_spool(bytes: &[u8]) -> Result<usize, String> {
    let mut count = 0usize;
    for raw in bytes.split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
        let v: Value = serde_json::from_slice(raw).map_err(|e| e.to_string())?;
        let obj = v.as_object().ok_or_else(|| "not an object".to_owned())?;
        if obj.contains_key("verdict_category")
            || obj.contains_key("reason_code")
            || obj.contains_key("event_seq")
        {
            return Err(format!("diagnostic record leaked into spool: {v}"));
        }
        if !obj.contains_key("event") || !obj.contains_key("channel") {
            return Err(format!("non-submission line in spool: {v}"));
        }
        count += 1;
    }
    Ok(count)
}

fn read_ledger_records(common: &Path, run: &str) -> Vec<Value> {
    let path = common
        .join("agent-flow/runs")
        .join(run)
        .join("ledger.jsonl");
    fs::read(path)
        .unwrap()
        .split(|b| *b == b'\n')
        .filter(|l| !l.is_empty())
        .map(|l| serde_json::from_slice::<Value>(l).unwrap())
        .collect()
}

#[test]
fn fixture_owner_subagent_duplicate_submitted_uncollected_and_spool_separation_e2e() {
    let h = Harness::new("e2e-flow");
    let (run, ws) = h.setup_work_render();

    let plain = h.af(&["continue", "--run", &run], &ws, &[]);
    assert_eq!(plain.code, 0);

    let bind_cmd = format!("af continue --run {run}");
    let bind_out = h.hook(
        "bind-host-worktree",
        Some("claude"),
        &post_bash(&bind_cmd, &ws, "sess-owner", &plain.stdout, None),
        &ws,
        &[],
    );
    assert_eq!(bind_out.code, 0, "bind stderr: {}", bind_out.stderr);
    let rendered: Value = serde_json::from_str(&bind_out.stdout).unwrap();
    let ctx = rendered["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap();
    assert!(ctx.contains("AF_ATTEMPT_TOKEN="), "ctx={ctx}");

    let events_after_bind = wait_for_diag_predicate(&h.common, &run, |evs| {
        evs.iter()
            .any(|e| e["verdict_category"] == "observed" && e["reason_code"] == "render_handed")
            && evs.iter().any(|e| {
                e["verdict_category"] == "submitted_uncollected"
                    && e["reason_code"] == "pending_ledger_collection"
            })
    });

    let handed_ev = events_after_bind
        .iter()
        .find(|e| e["verdict_category"] == "observed" && e["reason_code"] == "render_handed")
        .unwrap();
    assert_eq!(handed_ev["runtime"]["outcome"], "Context");
    assert_eq!(
        handed_ev["ledger_snapshot"]["read_source"],
        "dir_fresh_locked"
    );
    let ledger_pre = read_ledger_records(&h.common, &run);
    let last_pre = ledger_pre.last().unwrap();
    assert_eq!(handed_ev["ledger_snapshot"]["seq"], last_pre["seq"]);
    assert_eq!(handed_ev["ledger_snapshot"]["hash"], last_pre["hash"]);
    assert!(
        !ledger_pre.iter().any(|r| r["type"] == "render.submitted"),
        "fixture_submitted_uncollected requires ledger pre-collection"
    );

    let spool_path = ws.join(".agent-flow-scratch/renders.jsonl");
    let spool_before = fs::read(&spool_path).unwrap();
    assert_eq!(verify_pure_spool(&spool_before).unwrap(), 1);

    let sub_out = h.hook(
        "bind-host-worktree",
        Some("claude"),
        &post_bash("ls", &ws, "sess-owner", "", Some("subagent-1")),
        &ws,
        &[],
    );
    assert_eq!(sub_out.code, 0);
    assert!(sub_out.stdout.is_empty());
    assert_eq!(fs::read(&spool_path).unwrap(), spool_before);
    wait_for_unassociated_predicate(&h.common, |evs| {
        evs.iter().any(|e| {
            e["verdict_category"] == "normal_excluded" && e["reason_code"] == "subagent_call"
        })
    });

    let dup_a = h.hook(
        "bind-host-worktree",
        Some("claude"),
        &post_bash("ls", &ws, "sess-owner", "", None),
        &ws,
        &[],
    );
    assert_eq!(dup_a.code, 0);
    assert!(dup_a.stdout.is_empty());
    assert_eq!(fs::read(&spool_path).unwrap(), spool_before);
    wait_for_diag_predicate(&h.common, &run, |evs| {
        evs.iter().any(|e| {
            e["verdict_category"] == "normal_excluded" && e["reason_code"] == "already_handed"
        })
    });

    let c_collect = h.af(&["continue", "--run", &run], &ws, &[]);
    assert_eq!(c_collect.code, 0);
    let ledger_post = read_ledger_records(&h.common, &run);
    assert!(ledger_post.iter().any(|r| r["type"] == "render.submitted"));

    let plain2 = h.af(&["continue", "--run", &run], &ws, &[]);
    assert_eq!(plain2.code, 0);
    let dup_b = h.hook(
        "bind-host-worktree",
        Some("claude"),
        &post_bash(&bind_cmd, &ws, "sess-owner", &plain2.stdout, None),
        &ws,
        &[],
    );
    assert_eq!(dup_b.code, 0);
    let dup_b_v: Value = serde_json::from_str(&dup_b.stdout).unwrap();
    let ref_ctx = dup_b_v["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap();
    assert!(
        ref_ctx.starts_with("<<<af render-ref "),
        "ref_ctx={ref_ctx}"
    );
    wait_for_diag_predicate(&h.common, &run, |evs| {
        evs.iter().any(|e| {
            e["verdict_category"] == "normal_excluded" && e["reason_code"] == "held_reference_line"
        })
    });

    let spool_after = fs::read(&spool_path).unwrap();
    assert_eq!(verify_pure_spool(&spool_after).unwrap(), 2);
    let mut poisoned = spool_after;
    let fake_diag = json!({
        "schema": 1,
        "verdict_category": "observed",
        "reason_code": "render_handed",
        "event_seq": 99
    });
    poisoned.extend_from_slice(&serde_json::to_vec(&fake_diag).unwrap());
    poisoned.push(b'\n');
    assert!(
        verify_pure_spool(&poisoned).is_err(),
        "RED control must fail when diagnostic JSON is injected into renders.jsonl"
    );
}

type NormalizedRecord = (u64, String, Option<String>, Option<u64>, Value);

#[derive(Debug, Clone, PartialEq, Eq)]
struct RunOutcome {
    hook_stdout: String,
    hook_code: i32,
    sess_stdout: String,
    sess_code: i32,
    renders_bytes: Vec<u8>,
    decision_after: Value,
    normalized_ledger: Vec<NormalizedRecord>,
}

fn copy_dir_recursive(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for entry in fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let ft = entry.file_type().unwrap();
        let target = dst.join(entry.file_name());
        if ft.is_dir() {
            copy_dir_recursive(&entry.path(), &target);
        } else if ft.is_file() {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn normalized_records(common: &Path, run: &str) -> Vec<NormalizedRecord> {
    read_ledger_records(common, run)
        .into_iter()
        .map(|r| {
            (
                r["seq"].as_u64().unwrap(),
                r["type"].as_str().unwrap().to_owned(),
                r.get("task").and_then(Value::as_str).map(str::to_owned),
                r.get("attempt").and_then(Value::as_u64),
                r["payload"].clone(),
            )
        })
        .collect()
}

fn drive_one_cycle(
    h: &Harness,
    run: &str,
    ws: &Path,
    plain_stdout: &str,
    extra_env: &[(&str, &str)],
) -> RunOutcome {
    let bind_cmd = format!("af continue --run {run}");
    let b = h.hook(
        "bind-host-worktree",
        Some("claude"),
        &post_bash(&bind_cmd, ws, "sess-6modes", plain_stdout, None),
        ws,
        extra_env,
    );
    assert_eq!(b.code, 0, "bind code={}: {} {}", b.code, b.stdout, b.stderr);
    assert!(
        !b.stdout.is_empty(),
        "bind empty stdout (stderr={}); renders_exists={}",
        b.stderr,
        ws.join(".agent-flow-scratch/renders.jsonl").exists()
    );
    let sess_payload = json!({
        "hook_event_name": "SessionStart",
        "source": "compact",
        "session_id": "sess-6modes",
        "cwd": ws.to_string_lossy()
    });
    let s = h.hook(
        "session-render",
        Some("claude"),
        &sess_payload,
        ws,
        extra_env,
    );
    assert_eq!(
        s.code, 0,
        "session-render code={}: {} {}",
        s.code, s.stdout, s.stderr
    );
    let renders_bytes = fs::read(ws.join(".agent-flow-scratch/renders.jsonl")).unwrap();
    let cont = h.af(&["continue", "--run", run], ws, extra_env);
    assert_eq!(
        cont.code, 0,
        "continue failed: {}{}",
        cont.stdout, cont.stderr
    );
    let rep: Value = serde_json::from_str(cont.stdout.lines().next().unwrap()).unwrap();
    RunOutcome {
        hook_stdout: b.stdout,
        hook_code: b.code,
        sess_stdout: s.stdout,
        sess_code: s.code,
        renders_bytes,
        decision_after: rep["decision"].clone(),
        normalized_ledger: normalized_records(&h.common, run),
    }
}

#[test]
fn fixture_zero_impact_all_6_modes_and_write_cli_eviction_separation() {
    let h = Harness::new("e2e-6modes");
    let (run, ws) = h.setup_work_render();
    let plain = h.af(&["continue", "--run", &run], &ws, &[]);
    assert_eq!(plain.code, 0);

    let snap_run = h.root.join("snap_run");
    copy_dir_recursive(&h.common.join("agent-flow/runs").join(&run), &snap_run);
    let snap_scratch = h.root.join("snap_scratch");
    if ws.join(".agent-flow-scratch").is_dir() {
        copy_dir_recursive(&ws.join(".agent-flow-scratch"), &snap_scratch);
    }

    let restore = || {
        let diag = h.common.join("agent-flow/diagnostics");
        if fs::symlink_metadata(&diag).is_ok() {
            let _ = fs::set_permissions(&diag, fs::Permissions::from_mode(0o700));
            let _ = fs::remove_dir_all(&diag);
        }
        let run_dir = h.common.join("agent-flow/runs").join(&run);
        fs::copy(snap_run.join("ledger.jsonl"), run_dir.join("ledger.jsonl")).unwrap();
        let _ = fs::remove_file(run_dir.join("bindings.jsonl"));
        let _ = fs::remove_dir_all(run_dir.join("render"));
        let scratch = ws.join(".agent-flow-scratch");
        let _ = fs::remove_dir_all(&scratch);
        if snap_scratch.is_dir() {
            copy_dir_recursive(&snap_scratch, &scratch);
        }
    };

    restore();
    let disabled = drive_one_cycle(&h, &run, &ws, &plain.stdout, &[("AF_DIAG_DISABLED", "1")]);
    assert!(!h.common.join("agent-flow/diagnostics").exists());

    restore();
    let empty = drive_one_cycle(&h, &run, &ws, &plain.stdout, &[]);
    assert!(empty == disabled, "Empty differed from Disabled");

    restore();
    let diag = h.common.join("agent-flow/diagnostics");
    fs::create_dir_all(&diag).unwrap();
    let sat_meta = json!({
        "global_seq_floor": 0,
        "unsequenced_drops": 0,
        "timeout_drops_unknown": false,
        "total_bytes_cached": 50 * 1024 * 1024u64,
        "total_events_cached": 20_000u64,
        "last_drain_id": null,
        "streams": {},
        "overflow_evicted_count": 0
    });
    fs::write(
        diag.join(".meta.json"),
        serde_json::to_vec(&sat_meta).unwrap(),
    )
    .unwrap();
    let saturated = drive_one_cycle(&h, &run, &ws, &plain.stdout, &[]);
    assert!(saturated == disabled, "Saturated differed from Disabled");

    restore();
    fs::create_dir_all(&diag).unwrap();
    fs::set_permissions(&diag, fs::Permissions::from_mode(0o555)).unwrap();
    let write_failed = drive_one_cycle(&h, &run, &ws, &plain.stdout, &[]);
    let _ = fs::set_permissions(&diag, fs::Permissions::from_mode(0o700));
    assert!(
        write_failed == disabled,
        "Write-failed differed from Disabled"
    );

    restore();
    fs::create_dir_all(diag.join("runs").join(&run)).unwrap();
    fs::write(diag.join(".meta.json"), b"{corrupt-json").unwrap();
    fs::write(
        diag.join("runs").join(&run).join("events.jsonl"),
        b"{garbage\n",
    )
    .unwrap();
    let corrupted = drive_one_cycle(&h, &run, &ws, &plain.stdout, &[]);
    assert!(corrupted == disabled, "Corrupted differed from Disabled");

    restore();
    fs::create_dir_all(diag.join("runs").join(&run)).unwrap();
    fs::remove_dir_all(&diag).unwrap();
    let deleted = drive_one_cycle(&h, &run, &ws, &plain.stdout, &[]);
    assert_eq!(deleted, disabled, "Deleted differed from Disabled");

    let old_run = "019352e4-1234-789a-bcde-01d000000001";
    let old_stream = diag.join("runs").join(old_run);
    fs::create_dir_all(&old_stream).unwrap();
    let old_ev = json!({
        "schema": 1,
        "event_seq": 1,
        "ts": "2026-01-01T00:00:00Z",
        "verdict_category": "observed",
        "reason_code": "hook_judged"
    });
    let mut old_line = serde_json::to_vec(&old_ev).unwrap();
    old_line.push(b'\n');
    fs::write(old_stream.join("events.jsonl"), &old_line).unwrap();

    let status_out = h.af(
        &["status", "--worktree", "nonexistent-ignored"],
        &h.leader,
        &[],
    );
    let _ = status_out;
    let status_real = h.af(&["status"], &h.leader, &[]);
    assert_eq!(status_real.code, 0);
    assert!(
        old_stream.join("events.jsonl").exists(),
        "af status must stay read-only and never evict"
    );

    let cont_evict = h.af(&["continue", "--run", &run], &ws, &[]);
    assert_eq!(cont_evict.code, 0);
    assert!(
        !old_stream.exists(),
        "write CLI exit (continue) must trigger retention eviction"
    );
}

#[cfg(feature = "test-seams")]
#[test]
fn fixture_zero_impact_active_fsync_delay_nonblocking() {
    let h = Harness::new("e2e-fsync-delay");
    let (run, ws) = h.setup_work_render();
    let plain = h.af(&["continue", "--run", &run], &ws, &[]);
    assert_eq!(plain.code, 0);

    let gate = h.root.join("fsync.release");
    let sig = h.root.join("fsync.signal");
    let fault_spec = format!("fsync.delay:hold={}", gate.display());
    let bind_cmd = format!("af continue --run {run}");
    let body = serde_json::to_vec(&post_bash(
        &bind_cmd,
        &ws,
        "sess-delay",
        &plain.stdout,
        None,
    ))
    .unwrap();

    let mut child = Command::new(&h.installed)
        .args(["hook", "bind-host-worktree", "--host", "claude"])
        .current_dir(&ws)
        .env_clear()
        .env("PATH", clean_path())
        .env("HOME", &h.home)
        .env("LC_ALL", "C")
        .env("AF_TEST_DIAG_FAULT", &fault_spec)
        .env("AF_TEST_DIAG_SIGNAL", &sig)
        .env("AF_TEST_DIAG_BUDGET_MS", "5000")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    {
        let mut sin = child.stdin.take().unwrap();
        sin.write_all(&body).unwrap();
    }

    let mut out_pipe = child.stdout.take().unwrap();
    let mut err_pipe = child.stderr.take().unwrap();
    let mut stdout_buf = String::new();
    let mut stderr_buf = String::new();
    out_pipe.read_to_string(&mut stdout_buf).unwrap();
    err_pipe.read_to_string(&mut stderr_buf).unwrap();
    let status = child.wait().unwrap();

    assert_eq!(status.code(), Some(0), "stderr={stderr_buf}");
    let parsed: Value = serde_json::from_str(&stdout_buf).unwrap();
    assert!(
        parsed["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap()
            .contains("AF_ATTEMPT_TOKEN=")
    );
    assert!(!gate.exists());

    let dl = Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(text) = fs::read_to_string(&sig)
            && text.contains("fsync.delay.entered")
        {
            break;
        }
        assert!(
            Instant::now() < dl,
            "detached writer never entered fsync.delay"
        );
        thread::sleep(Duration::from_millis(5));
    }

    assert!(
        !gate.exists(),
        "hook exited and both pipes hit EOF BEFORE gate release"
    );
    fs::write(&gate, b"release").unwrap();

    wait_for_diag_predicate(&h.common, &run, |evs| {
        evs.iter()
            .any(|e| e["verdict_category"] == "observed" && e["reason_code"] == "render_handed")
    });
}
