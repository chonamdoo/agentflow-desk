use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

static COUNTER: AtomicU64 = AtomicU64::new(0);

pub struct Output {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

pub struct Fixture {
    pub root: PathBuf,
    pub leader: PathBuf,
    pub home: PathBuf,
    pub state: PathBuf,
}

impl Fixture {
    pub fn new(label: &str) -> Self {
        let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        let base = fs::canonicalize(std::env::temp_dir()).unwrap_or_else(|_| std::env::temp_dir());
        let root = base.join(format!(
            "af-reg-guard-{label}-{}-{seq}-{nanos}",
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

    pub fn common(&self) -> PathBuf {
        self.leader.join(".git")
    }

    pub fn installed_af(&self) -> PathBuf {
        self.common().join("agent-flow/kit/bin/af")
    }

    pub fn git_bin() -> &'static str {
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

    pub fn git(&self, cwd: &Path, args: &[&str]) -> String {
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

    pub fn run_bin(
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

    pub fn af(&self, args: &[&str], cwd: &Path, extra_env: &[(&str, &str)]) -> Output {
        self.run_bin(
            Path::new(env!("CARGO_BIN_EXE_af")),
            args,
            cwd,
            None,
            extra_env,
        )
    }

    pub fn hook(&self, name: &str, host: &str, payload: &Value, cwd: &Path) -> Output {
        let bytes = serde_json::to_vec(payload).expect("serialize hook payload");
        self.run_bin(
            &self.installed_af(),
            &["hook", name, "--host", host],
            cwd,
            Some(&bytes),
            &[],
        )
    }

    pub fn install(&self, extra_args: &[&str]) {
        let mut args = vec!["install"];
        args.extend_from_slice(extra_args);
        let out = self.af(&args, &self.leader, &[("AF_HUMAN_SURFACE", "1")]);
        assert_eq!(
            out.code, 0,
            "install failed: {}\n{}",
            out.stdout, out.stderr
        );
    }

    pub fn start_run(&self, spec_body: &str, extra_args: &[&str]) -> (String, String, PathBuf) {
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

pub fn write_executable(path: &Path, body: &str) {
    fs::write(path, body).expect("write executable");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod executable");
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

pub fn advance_to_work(fixture: &Fixture, run: &str, ws_path: &Path, criteria: &[&str]) -> Output {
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

pub fn write_work_handoff(fixture: &Fixture, run: &str, ws_path: &Path, objective: &str) -> String {
    let head_sha = fixture.git(ws_path, &["rev-parse", "HEAD"]);
    let (inv, attempt, spec_rev, plan_rev) =
        parse_render_header(&fixture.common(), run, "executing");
    let handoff = json!({
        "schema": 1,
        "binding": {
            "invocation": inv,
            "attempt": attempt,
            "spec_rev": spec_rev,
            "plan_rev": plan_rev,
            "sha": head_sha
        },
        "objective": objective,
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
    head_sha
}
