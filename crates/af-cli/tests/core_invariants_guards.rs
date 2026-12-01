use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_evidence::lint::{self, AddedLine, FileAdds, Spec};
use af_host::Host;
use af_host::decision::{Verdict, decision_out};
use af_host::event::{EventKind, normalize};
use serde_json::{Value, json};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct Output {
    code: i32,
    stdout: String,
    stderr: String,
}

struct Fixture {
    root: PathBuf,
    leader: PathBuf,
    home: PathBuf,
    state: PathBuf,
}

impl Fixture {
    fn new(label: &str) -> Self {
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        let base = fs::canonicalize(std::env::temp_dir()).unwrap_or_else(|_| std::env::temp_dir());
        let root = base.join(format!(
            "af-core-guard-{label}-{}-{seq}-{nanos}",
            std::process::id()
        ));
        let leader = root.join("leader");
        let home = root.join("home");
        let state = root.join("state");
        fs::create_dir_all(&leader).expect("create leader");
        fs::create_dir_all(&home).expect("create home");
        fs::create_dir_all(&state).expect("create state");
        let fixture = Self {
            root,
            leader,
            home,
            state,
        };
        fixture.git(&fixture.leader, &["init", "-q", "-b", "main"]);
        fs::write(fixture.leader.join("README.md"), "base\n").expect("write README");
        fixture.git(&fixture.leader, &["add", "README.md"]);
        fixture.git(
            &fixture.leader,
            &[
                "-c",
                "user.name=fixture",
                "-c",
                "user.email=fixture@example.invalid",
                "commit",
                "-q",
                "-m",
                "init",
            ],
        );
        fixture
    }

    fn common(&self) -> PathBuf {
        self.leader.join(".git")
    }

    fn installed_af(&self) -> PathBuf {
        self.common().join("agent-flow/kit/bin/af")
    }

    fn git_bin() -> &'static str {
        for candidate in [
            "/usr/bin/git",
            "/opt/homebrew/bin/git",
            "/usr/local/bin/git",
        ] {
            if Path::new(candidate).is_file() {
                return candidate;
            }
        }
        panic!("git binary not found");
    }

    fn git(&self, cwd: &Path, args: &[&str]) -> String {
        let out = Command::new(Self::git_bin())
            .args(args)
            .current_dir(cwd)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &self.home)
            .env("LC_ALL", "C")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .expect("spawn git");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    fn run_bin(
        &self,
        bin: &Path,
        args: &[&str],
        cwd: &Path,
        stdin_bytes: Option<&[u8]>,
        extra_env: &[(&str, &str)],
    ) -> Output {
        let mut cmd = Command::new(bin);
        cmd.args(args)
            .current_dir(cwd)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &self.home)
            .env("AGENT_FLOW_STATE_ROOT", &self.state)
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
        let mut child = cmd.spawn().expect("spawn af");
        if let Some(bytes) = stdin_bytes {
            let mut sin = child.stdin.take().expect("stdin pipe");
            sin.write_all(bytes).expect("write stdin");
        }
        let out = child.wait_with_output().expect("wait af");
        Output {
            code: out.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        }
    }

    fn af(&self, args: &[&str], cwd: &Path, extra_env: &[(&str, &str)]) -> Output {
        self.run_bin(
            Path::new(env!("CARGO_BIN_EXE_af")),
            args,
            cwd,
            None,
            extra_env,
        )
    }

    fn hook(&self, name: &str, host: &str, payload: &Value, cwd: &Path) -> Output {
        let bytes = serde_json::to_vec(payload).expect("serialize hook payload");
        self.run_bin(
            &self.installed_af(),
            &["hook", name, "--host", host],
            cwd,
            Some(&bytes),
            &[],
        )
    }

    fn install(&self, extra_args: &[&str]) {
        let mut args = vec!["install"];
        args.extend_from_slice(extra_args);
        let out = self.af(&args, &self.leader, &[("AF_HUMAN_SURFACE", "1")]);
        assert_eq!(
            out.code, 0,
            "install failed: {}\n{}",
            out.stdout, out.stderr
        );
    }

    fn start_run(&self, spec_body: &str, extra_args: &[&str]) -> (String, String, PathBuf) {
        let spec = self.root.join(format!(
            "spec-{}.md",
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::write(&spec, spec_body).expect("write spec");
        let mut args = vec![
            "start",
            "--composition",
            "core-stage1",
            "--spec",
            spec.to_str().expect("utf-8 spec path"),
        ];
        args.extend_from_slice(extra_args);
        let started = self.af(&args, &self.leader, &[("AF_HUMAN_SURFACE", "1")]);
        assert_eq!(
            started.code, 0,
            "start failed: {}\n{}",
            started.stdout, started.stderr
        );
        let first_line = started.stdout.lines().next().expect("start json line");
        let parsed: Value = serde_json::from_str(first_line).expect("parse start json");
        let run = parsed["run"].as_str().expect("run id").to_owned();
        let ws = parsed["ws"]["name"].as_str().expect("ws.name").to_owned();
        let ws_path = PathBuf::from(parsed["ws"]["path"].as_str().expect("ws.path"));
        (run, ws, ws_path)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn write_executable(path: &Path, body: &str) {
    fs::write(path, body).expect("write executable");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod executable");
}

fn snapshot_tree(root: &Path) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    fn walk(base: &Path, dir: &Path, map: &mut BTreeMap<String, String>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        let mut paths: Vec<PathBuf> = entries.filter_map(Result::ok).map(|e| e.path()).collect();
        paths.sort();
        for p in paths {
            let rel = p
                .strip_prefix(base)
                .expect("strip prefix")
                .to_string_lossy()
                .into_owned();
            let Ok(meta) = fs::symlink_metadata(&p) else {
                continue;
            };
            if meta.is_dir() {
                walk(base, &p, map);
            } else if meta.is_file() {
                map.insert(
                    rel,
                    af_core::ledger::sha256_hex(&fs::read(&p).expect("read file")),
                );
            }
        }
    }
    walk(root, root, &mut map);
    map
}

fn parse_render_header(common: &Path, run: &str, expected_phase: &str) -> (String, u64, u64, u64) {
    let render_dir = common.join("agent-flow/runs").join(run).join("render");
    let mut files: Vec<PathBuf> = fs::read_dir(&render_dir)
        .expect("read render dir")
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "md"))
        .collect();
    files.sort();
    for path in files.into_iter().rev() {
        let text = fs::read_to_string(&path).expect("read render");
        let Some(line) = text
            .lines()
            .find(|l| l.starts_with("run ") && l.contains(&format!("({expected_phase})")))
        else {
            continue;
        };
        let tokens: Vec<&str> = line.split(" · ").collect();
        let inv = tokens
            .iter()
            .find_map(|t| t.strip_prefix("invocation "))
            .expect("invocation token")
            .trim()
            .to_owned();
        let spec_rev: u64 = tokens
            .iter()
            .find_map(|t| t.strip_prefix("spec rev "))
            .expect("spec rev token")
            .trim()
            .parse()
            .expect("spec rev u64");
        let plan_rev: u64 = tokens
            .iter()
            .find_map(|t| t.strip_prefix("plan rev "))
            .expect("plan rev token")
            .trim()
            .parse()
            .expect("plan rev u64");
        let attempt: u64 = tokens
            .iter()
            .find_map(|t| t.strip_prefix("attempt "))
            .and_then(|a| a.split('/').nth(1))
            .expect("attempt token")
            .trim()
            .parse()
            .expect("attempt u64");
        return (inv, attempt, spec_rev, plan_rev);
    }
    panic!("no render file matching phase {expected_phase}");
}

fn commit_spec_if_dirty(fixture: &Fixture, ws_path: &Path) {
    if ws_path.join(".agent-flow/spec.md").is_file()
        && !fixture
            .git(
                ws_path,
                &["status", "--porcelain", "--", ".agent-flow/spec.md"],
            )
            .is_empty()
    {
        fixture.git(ws_path, &["add", "-f", "--", ".agent-flow/spec.md"]);
        fixture.git(
            ws_path,
            &[
                "-c",
                "user.name=worker",
                "-c",
                "user.email=worker@example.invalid",
                "commit",
                "-q",
                "-m",
                "spec",
            ],
        );
    }
}

fn advance_to_work(fixture: &Fixture, run: &str, ws_path: &Path, criteria: &[&str]) -> Output {
    commit_spec_if_dirty(fixture, ws_path);
    let step1 = fixture.af(
        &["continue", "--run", run],
        ws_path,
        &[("AF_HUMAN_SURFACE", "1")],
    );
    assert_eq!(
        step1.code, 0,
        "continue to plan failed: {}\n{}",
        step1.stdout, step1.stderr
    );
    let scratch = ws_path.join(".agent-flow-scratch");
    fs::create_dir_all(&scratch).expect("create scratch");
    let plan_file = scratch.join("plan.json");
    let plan = json!({
        "schema": 1,
        "spec_rev": 1,
        "tasks": [{
            "task_id": "t1",
            "title": "implement criteria",
            "criteria": criteria,
            "write_scope": ["**"]
        }]
    });
    fs::write(&plan_file, serde_json::to_vec(&plan).expect("plan json")).expect("write plan");
    let submit = fixture.af(
        &[
            "plan",
            "submit",
            plan_file.to_str().expect("plan path"),
            "--run",
            run,
        ],
        ws_path,
        &[("AF_HUMAN_SURFACE", "1")],
    );
    assert_eq!(
        submit.code, 0,
        "plan submit failed: {}\n{}",
        submit.stdout, submit.stderr
    );
    let _ = fs::remove_file(&plan_file);
    let step2 = fixture.af(
        &["continue", "--run", run],
        ws_path,
        &[("AF_HUMAN_SURFACE", "1")],
    );
    assert_eq!(
        step2.code, 0,
        "continue to work failed: {}\n{}",
        step2.stdout, step2.stderr
    );
    step2
}

#[test]
fn r1_spec_elided_preserves_inline_skill_body_and_diagnostics_is_readonly_without_session_leak() {
    let fixture = Fixture::new("r1-spec-elided");
    let skill_dir = fixture
        .leader
        .join(".agent-flow/project-skills/inline-guard");
    fs::create_dir_all(&skill_dir).expect("create skill dir");
    fs::write(
        skill_dir.join("SKILL.md"),
        "# Inline Guard Skill\n\nINLINE-SKILL-BODY-SENTINEL-238\n",
    )
    .expect("write skill");
    fixture.git(
        &fixture.leader,
        &["add", ".agent-flow/project-skills/inline-guard/SKILL.md"],
    );
    fixture.git(
        &fixture.leader,
        &[
            "-c",
            "user.name=fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "-q",
            "-m",
            "add project skill",
        ],
    );
    fixture.install(&["--hosts", "claude"]);

    let attach = fixture.af(
        &["skill", "attach", "inline-guard", "--node", "work"],
        &fixture.leader,
        &[("AF_HUMAN_SURFACE", "1")],
    );
    assert_eq!(
        attach.code, 0,
        "attach failed: {}\n{}",
        attach.stdout, attach.stderr
    );

    let mut spec = String::new();
    let filler = "SPEC-FILLER-UNIQUE-CHUNK ".repeat(35);
    let criteria: Vec<String> = (1..=12).map(|i| format!("S{i}")).collect();
    for id in &criteria {
        spec.push_str(&format!("- {id}: {filler} (verify: test test_ok)\n"));
    }
    let criteria_refs: Vec<&str> = criteria.iter().map(String::as_str).collect();

    let (run, ws, ws_path) = fixture.start_run(&spec, &[]);
    let cont = advance_to_work(&fixture, &run, &ws_path, &criteria_refs);

    let render_dir = fixture
        .common()
        .join("agent-flow/runs")
        .join(&run)
        .join("render");
    let mut render_files: Vec<PathBuf> = fs::read_dir(&render_dir)
        .expect("read render dir")
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "md"))
        .collect();
    render_files.sort();
    let work_render = render_files
        .into_iter()
        .rev()
        .find(|p| {
            fs::read_to_string(p)
                .map(|t| t.contains("INLINE-SKILL-BODY-SENTINEL-238"))
                .unwrap_or(false)
        })
        .expect("work render file with inline skill");
    let full_bytes = fs::read(&work_render).expect("read full render");
    assert!(
        full_bytes.len() > 10_000,
        "full render must exceed 10,000 B to exercise spec_elided; got {}",
        full_bytes.len()
    );

    let secret_session = "sess-r1-raw-secret-id-999";
    let bind_payload = json!({
        "hook_event_name": "PostToolUse",
        "tool_name": "Bash",
        "session_id": secret_session,
        "tool_use_id": "toolu_r1_bind",
        "cwd": ws_path.to_string_lossy(),
        "tool_input": {"command": format!("af continue --worktree {ws}")},
        "tool_response": {
            "stdout": cont.stdout,
            "stderr": "",
            "interrupted": false,
            "isImage": false
        }
    });
    let bound = fixture.hook("bind-host-worktree", "claude", &bind_payload, &ws_path);
    assert_eq!(
        bound.code, 0,
        "bind failed: {}\n{}",
        bound.stdout, bound.stderr
    );
    let out_json: Value = serde_json::from_str(&bound.stdout).expect("bind stdout json");
    let ctx = out_json["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .expect("additionalContext delivered");
    assert!(
        ctx.len() <= 10_000,
        "spec_elided context must fit within 10,000 B, got {}",
        ctx.len()
    );
    assert!(
        ctx.contains("INLINE-SKILL-BODY-SENTINEL-238"),
        "spec_elided must preserve inline skill body"
    );
    assert!(
        ctx.contains("<<<af render-pointer")
            && ctx.contains("the requirement text is in the render file named above"),
        "expected spec_elided marker in context"
    );
    assert!(
        !ctx.contains("SPEC-FILLER-UNIQUE-CHUNK"),
        "spec item filler must be elided from context"
    );

    let submitted_path = ws_path.join(".agent-flow-scratch/renders.jsonl");
    let submitted = fs::read_to_string(&submitted_path).expect("read renders.jsonl");
    assert!(
        submitted.contains("\"scope\":\"spec_elided\""),
        "expected spec_elided scope in renders.jsonl, got: {submitted}"
    );

    let diag_events_path = fixture
        .common()
        .join("agent-flow/diagnostics/runs")
        .join(&run)
        .join("events.jsonl");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    loop {
        let content = fs::read_to_string(&diag_events_path).unwrap_or_default();
        if content.contains(secret_session) {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for detached diagnostic writer to flush bind event"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }

    let diag_root = fixture.common().join("agent-flow/diagnostics");
    let before = snapshot_tree(&diag_root);
    let diag = fixture.af(
        &["status", "--diagnostics", "--run", &run],
        &fixture.leader,
        &[],
    );
    assert_eq!(diag.code, 0, "status --diagnostics failed: {}", diag.stderr);
    let parsed_diag: Value = serde_json::from_str(&diag.stdout).expect("diagnostics json");
    assert_eq!(parsed_diag["diagnostics"]["schema"], 1);
    let streams = parsed_diag["diagnostics"]["streams"]
        .as_array()
        .expect("streams array");
    let run_stream = streams
        .iter()
        .find(|s| s["stream"].as_str() == Some(format!("runs/{run}").as_str()))
        .expect("run diagnostics stream");
    let listed = run_stream["listed"].as_array().expect("listed events");
    assert!(
        listed
            .iter()
            .any(|e| e["hook_name"].as_str() == Some("bind-host-worktree")),
        "expected bind-host-worktree diagnostic event: {parsed_diag}"
    );
    assert!(
        !diag.stdout.contains(secret_session) && !diag.stderr.contains(secret_session),
        "status --diagnostics must never leak raw session_id"
    );
    let after = snapshot_tree(&diag_root);
    assert_eq!(
        before, after,
        "status --diagnostics must be strictly read-only"
    );
}

#[test]
fn r2_r3_posttool_exit_2_forbidden_for_codex_omp_pi_and_absent_exit_code_is_null() {
    let verdicts = [
        Verdict::Allow,
        Verdict::Block("blocked".to_owned()),
        Verdict::JudgeError,
        Verdict::BindFailed("bind failed".to_owned()),
        Verdict::LeaderChanged("leader changed".to_owned()),
        Verdict::Context("context".to_owned()),
        Verdict::Notice("notice".to_owned()),
        Verdict::StopBlock("stop".to_owned()),
        Verdict::StopNote("note".to_owned()),
    ];
    for host in [Host::Codex, Host::Omp, Host::Pi] {
        for event in [EventKind::PostTool, EventKind::PostToolFailure] {
            for verdict in &verdicts {
                let out = decision_out(host, event, verdict);
                assert_ne!(
                    out.exit_code, 2,
                    "PostTool exit 2 forbidden for {host:?} {event:?} {verdict:?}"
                );
                assert_eq!(out.exit_code, 0);
            }
        }
    }

    let cases: &[(Host, Value)] = &[
        (
            Host::Claude,
            json!({
                "hook_event_name": "PostToolUse",
                "tool_name": "Bash",
                "session_id": "s1",
                "tool_input": {"command": "pytest"},
                "tool_response": {"stdout": "ok", "stderr": ""}
            }),
        ),
        (
            Host::Codex,
            json!({
                "hook_event_name": "PostToolUse",
                "tool_name": "Bash",
                "session_id": "s1",
                "tool_input": {"command": "pytest"},
                "tool_response": "ok"
            }),
        ),
        (
            Host::Omp,
            json!({
                "hook_event_name": "tool_result",
                "toolName": "bash",
                "session_id": "s1",
                "input": {"command": "pytest"},
                "details": {}
            }),
        ),
        (
            Host::Pi,
            json!({
                "hook_event_name": "tool_result",
                "toolName": "bash",
                "session_id": "s1",
                "input": {"command": "pytest"},
                "details": {}
            }),
        ),
        (
            Host::Agy,
            json!({
                "hook_event_name": "PostToolUse",
                "conversationId": "c1",
                "toolCall": {"id": "tc1", "name": "run_command", "args": {"CommandLine": "pytest"}}
            }),
        ),
        (
            Host::Omp,
            json!({
                "hook_event_name": "tool_result",
                "toolName": "bash",
                "session_id": "s1",
                "input": {"command": "pytest"},
                "details": {"exitCode": -1}
            }),
        ),
        (
            Host::Omp,
            json!({
                "hook_event_name": "tool_result",
                "toolName": "bash",
                "session_id": "s1",
                "input": {"command": "pytest"},
                "details": {"exitCode": 256}
            }),
        ),
        (
            Host::Omp,
            json!({
                "hook_event_name": "tool_result",
                "toolName": "bash",
                "session_id": "s1",
                "input": {"command": "pytest"},
                "details": {"exitCode": "0"}
            }),
        ),
    ];
    for (host, payload) in cases {
        let raw = serde_json::to_vec(payload).expect("serialize payload");
        let mapped = normalize(*host, &raw).expect("valid host payload");
        assert_eq!(
            mapped.exit_code, None,
            "absent/invalid exit_code must map to None (null), not 0 for {host:?}: {payload}"
        );
    }

    let fixture = Fixture::new("r2-r3-spool");
    fixture.install(&["--hosts", "claude,codex,omp,pi"]);
    let (_run, ws, ws_path) = fixture.start_run("- S1: checks spool (verify: test test_ok)\n", &[]);
    let cont = fixture.af(
        &["continue", "--worktree", &ws],
        &ws_path,
        &[("AF_HUMAN_SURFACE", "1")],
    );
    assert_eq!(cont.code, 0, "continue failed: {}", cont.stderr);

    let bad_bind = json!({
        "hook_event_name": "PostToolUse",
        "tool_name": "Bash",
        "session_id": "sess-codex-bad",
        "tool_use_id": "toolu_bad_bind",
        "cwd": ws_path.to_string_lossy(),
        "tool_input": {"command": format!("af continue --worktree {ws}")},
        "tool_response": "status_json: {\"run\":\"00000000-0000-7000-8000-000000000001\"}\nnext_command: af continue --worktree int-fake\n"
    });
    for host in ["codex", "omp", "pi"] {
        let res = fixture.hook("bind-host-worktree", host, &bad_bind, &ws_path);
        assert_ne!(
            res.code, 2,
            "bind-host-worktree for {host} must never exit 2"
        );
        assert_eq!(res.code, 0);
    }

    let bind_codex = json!({
        "hook_event_name": "PostToolUse",
        "tool_name": "Bash",
        "session_id": "sess-codex-r3",
        "tool_use_id": "toolu_c_bind",
        "cwd": ws_path.to_string_lossy(),
        "tool_input": {"command": format!("af continue --worktree {ws}")},
        "tool_response": cont.stdout
    });
    assert_eq!(
        fixture
            .hook("bind-host-worktree", "codex", &bind_codex, &ws_path)
            .code,
        0
    );

    let spool_payload = json!({
        "hook_event_name": "PostToolUse",
        "tool_name": "Bash",
        "session_id": "sess-codex-r3",
        "tool_use_id": "toolu_c_spool",
        "cwd": ws_path.to_string_lossy(),
        "tool_input": {"command": "echo hi"},
        "tool_response": "hi\n"
    });
    let spooled = fixture.hook("spool-command-run", "codex", &spool_payload, &ws_path);
    assert_eq!(spooled.code, 0, "spool failed: {}", spooled.stderr);
    let spool_file = ws_path.join(".agent-flow-scratch/commands.jsonl");
    let raw = fs::read_to_string(&spool_file).expect("read commands.jsonl");
    let last_line = raw.lines().last().expect("at least one spool record");
    let rec: Value = serde_json::from_str(last_line).expect("parse spool record");
    assert_eq!(
        rec["exit_code"],
        Value::Null,
        "absent exit_code must be spooled as null, not 0: {rec}"
    );
}

fn find_latest_verify_receipt(common: &Path, run: &str) -> Value {
    let verify_dir = common.join("agent-flow/runs").join(run).join("verify");
    let mut receipts: Vec<PathBuf> = fs::read_dir(&verify_dir)
        .expect("read verify dir")
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    receipts.sort();
    let latest = receipts.pop().expect("at least one verify receipt");
    serde_json::from_slice(&fs::read(latest).expect("read receipt")).expect("parse receipt json")
}

#[test]
fn r5_kit_lint_gates_read_only_pinned_profile_and_fail_closed_on_symlink_or_unreadable() {
    let size_spec = Spec::from_json("size-limits", &json!({"exclude": [], "max_file_lines": 3}))
        .expect("valid size-limits spec");
    let sample_adds = vec![FileAdds {
        path: b"../escape.txt".to_vec(),
        lines: vec![AddedLine {
            no: 1,
            text: b"a".to_vec(),
            unterminated: false,
        }],
    }];
    let mut fail_counter =
        |_path: &[u8]| -> Result<Option<u64>, String> { Err("unsafe path".to_owned()) };
    assert!(
        lint::run(&size_spec, &sample_adds, ".", &mut fail_counter).is_err(),
        "unreadable/escaping file must fail closed"
    );

    let fixture = Fixture::new("r5-lint-pinned");
    let tools_dir = fixture.root.join("tools");
    fs::create_dir_all(&tools_dir).expect("create tools dir");
    let python_bin = tools_dir.join("python3");
    write_executable(
        &python_bin,
        r#"#!/bin/sh
if [ "$1" = "--version" ]; then
  echo "Python 3.12.0"
  exit 0
fi
if [ -n "${AF_VERIFY_JUNIT:-}" ]; then
  printf '<testsuite tests="1" failures="0"><testcase classname="gate" name="test_ok"/></testsuite>\n' > "$AF_VERIFY_JUNIT"
fi
exit 0
"#,
    );
    fs::write(fixture.leader.join("gate.py"), "pass\n").expect("write gate.py");
    fixture.git(&fixture.leader, &["add", "gate.py"]);
    fixture.git(
        &fixture.leader,
        &[
            "-c",
            "user.name=fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "-q",
            "-m",
            "add gate.py",
        ],
    );
    let python_tc = format!("python={}", python_bin.display());
    fixture.install(&["--ci", "--toolchain", &python_tc]);
    let profiles_dir = fixture.leader.join(".agent-flow/profiles");
    fs::create_dir_all(&profiles_dir).expect("create profiles dir");
    let strict_profile = "id: fixture\nbranching:\n  base: main\n  integration: main\npr:\n  target_branch: main\ngates:\n  - id: test\n    command: [\"python3\", \"gate.py\"]\n    required: true\njudge_inputs: [\"gate.py\"]\nlint:\n  size-limits:\n    max_line_length: 40\n    max_file_lines: 5\n";
    fs::write(profiles_dir.join("fixture.yaml"), strict_profile).expect("write profile");

    let (run, _ws, ws_path) = fixture.start_run(
        "- S1: lint check (verify: test test_ok)\n",
        &["--profile", "fixture"],
    );
    advance_to_work(&fixture, &run, &ws_path, &["S1"]);

    let outside_big = fixture.root.join("outside-huge.txt");
    fs::write(&outside_big, "line\n".repeat(100)).expect("write outside huge file");
    let relaxed_profile = "id: fixture\nbranching:\n  base: main\n  integration: main\npr:\n  target_branch: main\ngates:\n  - id: test\n    command: [\"python3\", \"gate.py\"]\n    required: true\njudge_inputs: [\"gate.py\"]\nlint:\n  size-limits:\n    max_line_length: 999\n";
    fs::write(profiles_dir.join("fixture.yaml"), relaxed_profile).expect("relax leader profile");
    fs::create_dir_all(ws_path.join(".agent-flow/profiles")).expect("create ws profiles dir");
    fs::write(
        ws_path.join(".agent-flow/profiles/fixture.yaml"),
        "id: fixture\n",
    )
    .expect("strip worker profile");
    fs::write(ws_path.join("wide.txt"), format!("{}\n", "x".repeat(46))).expect("write wide.txt");
    std::os::unix::fs::symlink(&outside_big, ws_path.join("escape-link.txt"))
        .expect("create symlink");
    fixture.git(
        &ws_path,
        &[
            "add",
            "-f",
            "wide.txt",
            "escape-link.txt",
            ".agent-flow/profiles/fixture.yaml",
        ],
    );
    fixture.git(
        &ws_path,
        &[
            "-c",
            "user.name=worker",
            "-c",
            "user.email=worker@example.invalid",
            "commit",
            "-q",
            "-m",
            "wide line and symlink",
        ],
    );

    let head_sha = fixture.git(&ws_path, &["rev-parse", "HEAD"]);
    let (inv, attempt, spec_rev, plan_rev) =
        parse_render_header(&fixture.common(), &run, "executing");
    let handoff = json!({
        "schema": 1,
        "binding": {
            "invocation": inv,
            "attempt": attempt,
            "spec_rev": spec_rev,
            "plan_rev": plan_rev,
            "sha": head_sha
        },
        "objective": "lint test",
        "non_goals": [],
        "decisions": [],
        "remaining_criteria": [],
        "blockers": [],
        "evidence_refs": [],
        "uncommitted_diff_digest": null,
        "open_decisions": []
    });
    fs::write(
        ws_path.join(".agent-flow-scratch/handoff.json"),
        serde_json::to_vec(&handoff).expect("handoff json"),
    )
    .expect("write handoff");

    let cont = fixture.af(
        &["continue", "--run", &run],
        &ws_path,
        &[("AF_HUMAN_SURFACE", "1")],
    );
    assert!(
        cont.code == 0 || cont.code == 2,
        "unexpected continue code {}: {}\n{}",
        cont.code,
        cont.stdout,
        cont.stderr
    );
    let receipt = find_latest_verify_receipt(&fixture.common(), &run);
    let lint_gate = receipt["gates"]
        .as_array()
        .expect("gates array")
        .iter()
        .find(|g| g["id"].as_str() == Some("lint.size-limits"))
        .expect("lint.size-limits receipt");
    assert_eq!(lint_gate["outcome"], "fail");
    assert_eq!(lint_gate["params"]["max_line_length"], 40);
    let findings = lint_gate["findings"].as_array().expect("findings array");
    assert!(
        findings
            .iter()
            .any(|f| f["path"] == "wide.txt" && f["rule"] == "line_length"),
        "expected pinned max_line_length finding on wide.txt: {findings:?}"
    );
    assert!(
        !findings
            .iter()
            .any(|f| f["path"] == "escape-link.txt" && f["rule"] == "file_lines"),
        "symlink outside checkout must never be followed: {findings:?}"
    );

    let fixture_err = Fixture::new("r5-lint-unreadable-diff");
    let err_tools = fixture_err.root.join("tools");
    fs::create_dir_all(&err_tools).expect("create err tools dir");
    let err_python = err_tools.join("python3");
    write_executable(
        &err_python,
        r#"#!/bin/sh
if [ "$1" = "--version" ]; then
  echo "Python 3.12.0"
  exit 0
fi
if [ -n "${AF_VERIFY_JUNIT:-}" ]; then
  printf '<testsuite tests="1" failures="0"><testcase classname="gate" name="test_ok"/></testsuite>\n' > "$AF_VERIFY_JUNIT"
fi
exit 0
"#,
    );
    let fail_toggle = fixture_err.root.join("fail-diff.flag");
    let git_wrapper = err_tools.join("git");
    write_executable(
        &git_wrapper,
        &format!(
            "#!/bin/sh\n\
             if [ -f '{}' ]; then\n\
               for arg in \"$@\"; do\n\
                 if [ \"$arg\" = \"diff\" ]; then\n\
                   echo 'fatal: unreadable-diff-marker' >&2\n\
                   exit 128\n\
                 fi\n\
               done\n\
             fi\n\
             exec '{}' \"$@\"\n",
            fail_toggle.display(),
            Fixture::git_bin()
        ),
    );
    fs::write(fixture_err.leader.join("gate.py"), "pass\n").expect("write gate.py");
    let err_profiles = fixture_err.leader.join(".agent-flow/profiles");
    fs::create_dir_all(&err_profiles).expect("create profiles");
    fs::write(
        err_profiles.join("fixture.yaml"),
        "id: fixture\nbranching:\n  base: main\n  integration: main\npr:\n  target_branch: main\ngates:\n  - id: test\n    command: [\"python3\", \"gate.py\"]\n    required: true\njudge_inputs: [\"gate.py\"]\nlint:\n  secret-scan: {}\n",
    )
    .expect("write secret-scan profile");
    fixture_err.git(
        &fixture_err.leader,
        &["add", "gate.py", ".agent-flow/profiles/fixture.yaml"],
    );
    fixture_err.git(
        &fixture_err.leader,
        &[
            "-c",
            "user.name=fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "-q",
            "-m",
            "add secret-scan profile",
        ],
    );
    let git_tc = format!("git={}", git_wrapper.display());
    let py_tc = format!("python={}", err_python.display());
    fixture_err.install(&["--ci", "--toolchain", &git_tc, "--toolchain", &py_tc]);

    let (run_e, _ws_e, ws_path_e) = fixture_err.start_run(
        "- S1: unreadable diff (verify: test test_ok)\n",
        &["--profile", "fixture"],
    );
    advance_to_work(&fixture_err, &run_e, &ws_path_e, &["S1"]);
    fs::write(ws_path_e.join("clean.txt"), "ok\n").expect("write clean.txt");
    fixture_err.git(&ws_path_e, &["add", "clean.txt"]);
    fixture_err.git(
        &ws_path_e,
        &[
            "-c",
            "user.name=worker",
            "-c",
            "user.email=worker@example.invalid",
            "commit",
            "-q",
            "-m",
            "clean commit",
        ],
    );
    let sha_e = fixture_err.git(&ws_path_e, &["rev-parse", "HEAD"]);
    let (inv_e, att_e, srev_e, prev_e) =
        parse_render_header(&fixture_err.common(), &run_e, "executing");
    fs::write(
        ws_path_e.join(".agent-flow-scratch/handoff.json"),
        serde_json::to_vec(&json!({
            "schema": 1,
            "binding": {
                "invocation": inv_e,
                "attempt": att_e,
                "spec_rev": srev_e,
                "plan_rev": prev_e,
                "sha": sha_e
            },
            "objective": "clean",
            "non_goals": [],
            "decisions": [],
            "remaining_criteria": [],
            "blockers": [],
            "evidence_refs": [],
            "uncommitted_diff_digest": null,
            "open_decisions": []
        }))
        .expect("handoff json"),
    )
    .expect("write handoff");

    fs::write(&fail_toggle, "1").expect("enable diff failure");
    let cont_e = fixture_err.af(
        &["continue", "--run", &run_e],
        &ws_path_e,
        &[("AF_HUMAN_SURFACE", "1")],
    );
    let receipt_e = find_latest_verify_receipt(&fixture_err.common(), &run_e);
    let secret_gate = receipt_e["gates"]
        .as_array()
        .expect("gates array")
        .iter()
        .find(|g| g["id"].as_str() == Some("lint.secret-scan"))
        .expect("lint.secret-scan receipt");
    assert_eq!(secret_gate["outcome"], "error");
    assert_eq!(secret_gate["reason"], "diff_unavailable");
    assert!(secret_gate.get("findings").is_none());
    let first_e: Value = serde_json::from_str(cont_e.stdout.lines().next().expect("continue json"))
        .expect("parse continue");
    let dec_e = first_e["decision"]["decision"].as_str().unwrap_or("");
    assert!(
        dec_e != "done" && dec_e != "review",
        "unreadable diff must never pass verify: {first_e}"
    );
}

#[test]
fn r8_managed_user_skills_verify_ed25519_enforce_team_bound_and_pin_tree_mismatch_vs_record_unreadable()
 {
    let fixture = Fixture::new("r8-managed-user-skills");
    fixture.install(&["--ci"]);

    let pub_key_hex = "8a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c";
    let key_id = "34750f98bd59fcfc";
    let valid_sig = "84d976a64b229ddefd2db89f155d5db73fd4701a5fcf3cf1c3954d90048eddec336921568148252badd89e9e049fd2a734899cf23ae47635e31159d25d81740c";
    let bad_sig = "94d976a64b229ddefd2db89f155d5db73fd4701a5fcf3cf1c3954d90048eddec336921568148252badd89e9e049fd2a734899cf23ae47635e31159d25d81740c";

    let key_file = fixture.root.join("trusted.pub");
    fs::write(&key_file, format!("af-skill-key/1 ed25519 {pub_key_hex}\n"))
        .expect("write trust key");
    let trust_add = fixture.af(
        &[
            "skill",
            "user",
            "trust-key",
            "add",
            key_file.to_str().expect("key path"),
        ],
        &fixture.leader,
        &[("AF_HUMAN_SURFACE", "1")],
    );
    assert_eq!(
        trust_add.code, 0,
        "trust-key add failed: {}\n{}",
        trust_add.stdout, trust_add.stderr
    );
    let trust_json: Value = serde_json::from_str(&trust_add.stdout).expect("trust json");
    assert_eq!(trust_json["status"], "added");
    assert_eq!(trust_json["id"], key_id);

    let rel_dir = fixture.root.join("release-qa-summary");
    fs::create_dir_all(rel_dir.join("references")).expect("create release dir");
    fs::write(rel_dir.join("SKILL.md"), b"hello\n").expect("write SKILL.md");
    fs::write(rel_dir.join("references/a.md"), b"a\n").expect("write references/a.md");

    let skill_sha = af_core::ledger::sha256_hex(b"hello\n");
    let ref_sha = af_core::ledger::sha256_hex(b"a\n");
    let envelope_json = |sig: &str| {
        format!(
            "{{\"schema\":1,\"manifest\":{{\"name\":\"qa-summary\",\"version\":\"1.0.0\",\"files\":[{{\"path\":\"SKILL.md\",\"sha256\":\"{skill_sha}\",\"size\":6}},{{\"path\":\"references/a.md\",\"sha256\":\"{ref_sha}\",\"size\":2}}]}},\"signer\":\"{key_id}\",\"sig\":\"{sig}\"}}"
        )
    };

    let bad_env_file = fixture.root.join("bad.sig.json");
    fs::write(&bad_env_file, envelope_json(bad_sig)).expect("write bad sig");
    let bad_put = fixture.af(
        &[
            "skill",
            "user",
            "put",
            "qa-summary",
            "--from",
            rel_dir.to_str().expect("rel dir"),
            "--signature",
            bad_env_file.to_str().expect("bad env path"),
        ],
        &fixture.leader,
        &[("AF_HUMAN_SURFACE", "1")],
    );
    assert_eq!(
        bad_put.code, 2,
        "bad Ed25519 signature must be rejected: {}\n{}",
        bad_put.stdout, bad_put.stderr
    );
    assert!(
        !fixture.state.join("skills/qa-summary").exists(),
        "rejected release must not install files"
    );

    let good_env_file = fixture.root.join("good.sig.json");
    fs::write(&good_env_file, envelope_json(valid_sig)).expect("write good sig");
    let good_put = fixture.af(
        &[
            "skill",
            "user",
            "put",
            "qa-summary",
            "--from",
            rel_dir.to_str().expect("rel dir"),
            "--signature",
            good_env_file.to_str().expect("good env path"),
        ],
        &fixture.leader,
        &[("AF_HUMAN_SURFACE", "1")],
    );
    assert_eq!(
        good_put.code, 0,
        "valid Ed25519 signature must be accepted: {}\n{}",
        good_put.stdout, good_put.stderr
    );
    assert!(fixture.state.join("skills/qa-summary/SKILL.md").is_file());

    let proj_skill = fixture.leader.join(".agent-flow/project-skills/qa-summary");
    fs::create_dir_all(&proj_skill).expect("create project skill");
    fs::write(proj_skill.join("SKILL.md"), "# team qa-summary\n").expect("write team skill");

    let write_team = |extra: &str| {
        let yaml = format!(
            "schema: 1\nskills:\n  - {{name: qa-summary, source: repo, path: .agent-flow/project-skills/qa-summary{extra}}}\nattach:\n  core-stage1@1:\n    work: [qa-summary]\n"
        );
        fs::write(fixture.leader.join(".agent-flow/team.yaml"), yaml).expect("write team.yaml");
    };
    write_team("");

    let check_ws9 = fixture.af(&["skill", "check"], &fixture.leader, &[]);
    assert_eq!(
        check_ws9.code, 0,
        "team_bound pristine managed must pass: {}",
        check_ws9.stderr
    );
    let j_ws9: Value = serde_json::from_str(&check_ws9.stdout).expect("check json");
    let warn_codes = |doc: &Value| -> Vec<String> {
        doc["warnings"]
            .as_array()
            .expect("warnings array")
            .iter()
            .filter_map(|w| w["code"].as_str().map(str::to_owned))
            .collect()
    };
    let err_codes = |doc: &Value| -> Vec<String> {
        doc["errors"]
            .as_array()
            .expect("errors array")
            .iter()
            .filter_map(|e| e["code"].as_str().map(str::to_owned))
            .collect()
    };
    assert!(
        warn_codes(&j_ws9).contains(&"W-S9".to_owned()),
        "expected W-S9 warning when team declares skill: {j_ws9}"
    );
    assert!(err_codes(&j_ws9).is_empty(), "expected no errors: {j_ws9}");
    let work_row = j_ws9["nodes"]["work"]
        .as_array()
        .expect("work node")
        .iter()
        .find(|r| r["name"] == "qa-summary")
        .expect("qa-summary row");
    assert_eq!(work_row["tier"], "project");

    fs::write(
        fixture.state.join("skills/qa-summary/SKILL.md"),
        b"hand-edited-after-put\n",
    )
    .expect("tamper managed tree");

    let check_tm_non_shadow = fixture.af(&["skill", "check"], &fixture.leader, &[]);
    assert_eq!(
        check_tm_non_shadow.code, 2,
        "TreeMismatch on non-shadowable team skill must fail with V23"
    );
    let j_tm_ns: Value = serde_json::from_str(&check_tm_non_shadow.stdout).expect("tm json");
    assert!(
        warn_codes(&j_tm_ns).contains(&"W-S10".to_owned()),
        "{j_tm_ns}"
    );
    assert!(err_codes(&j_tm_ns).contains(&"V23".to_owned()), "{j_tm_ns}");

    write_team(", shadowable: true");
    let check_tm_shadow = fixture.af(&["skill", "check"], &fixture.leader, &[]);
    assert_eq!(
        check_tm_shadow.code, 0,
        "TreeMismatch on shadowable team skill is treated as hand-placed and shadows: {}\n{}",
        check_tm_shadow.stdout, check_tm_shadow.stderr
    );
    let j_tm_s: Value = serde_json::from_str(&check_tm_shadow.stdout).expect("tm shadow json");
    assert!(
        warn_codes(&j_tm_s).contains(&"W-S10".to_owned()),
        "{j_tm_s}"
    );
    assert!(warn_codes(&j_tm_s).contains(&"W-S2".to_owned()), "{j_tm_s}");
    assert!(err_codes(&j_tm_s).is_empty(), "{j_tm_s}");
    let tm_row = j_tm_s["nodes"]["work"]
        .as_array()
        .expect("work node")
        .iter()
        .find(|r| r["name"] == "qa-summary")
        .expect("qa-summary row");
    assert_eq!(tm_row["tier"], "user");

    write_team(", lock: true, shadowable: true");
    let check_tm_locked = fixture.af(&["skill", "check"], &fixture.leader, &[]);
    assert_eq!(check_tm_locked.code, 2, "locked team skill must reject V23");
    let j_tm_lk: Value = serde_json::from_str(&check_tm_locked.stdout).expect("locked json");
    assert!(err_codes(&j_tm_lk).contains(&"V23".to_owned()), "{j_tm_lk}");

    write_team("");
    fs::write(fixture.state.join("skills-managed.json"), "{corrupt-record")
        .expect("corrupt managed record");

    let check_ru_team = fixture.af(&["skill", "check"], &fixture.leader, &[]);
    assert_eq!(
        check_ru_team.code, 0,
        "RecordUnreadable under team_bound must exclude user copy without V23: {}\n{}",
        check_ru_team.stdout, check_ru_team.stderr
    );
    let j_ru_team: Value = serde_json::from_str(&check_ru_team.stdout).expect("ru team json");
    assert!(
        warn_codes(&j_ru_team).contains(&"W-S10".to_owned()),
        "expected W-S10 for RecordUnreadable: {j_ru_team}"
    );
    assert!(
        err_codes(&j_ru_team).is_empty(),
        "RecordUnreadable under team_bound must not trigger V23: {j_ru_team}"
    );
    let ru_team_row = j_ru_team["nodes"]["work"]
        .as_array()
        .expect("work node")
        .iter()
        .find(|r| r["name"] == "qa-summary")
        .expect("qa-summary row");
    assert_eq!(ru_team_row["tier"], "project");

    fs::remove_file(fixture.leader.join(".agent-flow/team.yaml")).expect("remove team.yaml");
    let attach_local = fixture.af(
        &["skill", "attach", "qa-summary", "--node", "work"],
        &fixture.leader,
        &[("AF_HUMAN_SURFACE", "1")],
    );
    assert_eq!(
        attach_local.code, 0,
        "attach qa-summary failed: {}\n{}",
        attach_local.stdout, attach_local.stderr
    );
    let check_ru_unbound = fixture.af(&["skill", "check"], &fixture.leader, &[]);
    assert_eq!(
        check_ru_unbound.code, 0,
        "RecordUnreadable without team_bound must fall back to placement: {}\n{}",
        check_ru_unbound.stdout, check_ru_unbound.stderr
    );
    let j_ru_unb: Value = serde_json::from_str(&check_ru_unbound.stdout).expect("ru unbound json");
    assert!(
        warn_codes(&j_ru_unb).contains(&"W-S10".to_owned()),
        "{j_ru_unb}"
    );
    assert!(err_codes(&j_ru_unb).is_empty(), "{j_ru_unb}");
    let ru_unb_row = j_ru_unb["nodes"]["work"]
        .as_array()
        .expect("work node")
        .iter()
        .find(|r| r["name"] == "qa-summary")
        .expect("qa-summary row");
    assert_eq!(ru_unb_row["tier"], "user");
}
