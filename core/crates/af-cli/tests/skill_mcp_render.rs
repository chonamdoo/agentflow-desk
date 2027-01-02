use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use af_core::ledger::sha256_hex;
use af_core::render::{
    LINE_WITHHELD, SKILL_INDEX_RULE, SKILL_MCP_INDEX_RULE, SKILL_MCP_REQUIRED_READ_RULE,
};
use serde_json::{Value, json};

static NEXT_FIXTURE: AtomicU64 = AtomicU64::new(0);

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
        let root = loop {
            let index = NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed);
            let path =
                std::env::temp_dir().join(format!("af-{label}-{}-{index}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => break path.canonicalize().unwrap(),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("{e}"),
            }
        };
        let home = root.join("home");
        let state = root.join("state");
        let leader = root.join("leader");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&state).unwrap();
        fs::create_dir_all(&leader).unwrap();
        let f = Self {
            root,
            leader,
            home,
            state,
        };
        f.git(&f.leader, &["init", "-q", "-b", "main"]);
        fs::write(f.leader.join("README.md"), "base\n").unwrap();
        f.git(&f.leader, &["add", "README.md"]);
        f.git(
            &f.leader,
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
        f
    }

    fn common(&self) -> PathBuf {
        self.leader.join(".git")
    }

    fn git(&self, cwd: &Path, args: &[&str]) {
        let out = Command::new("git")
            .args(args)
            .current_dir(cwd)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("HOME", &self.home)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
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
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("HOME", &self.home)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("AGENT_FLOW_STATE_ROOT", &self.state)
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
        let bytes = serde_json::to_vec(payload).unwrap();
        self.run_bin(
            &self.common().join("agent-flow/kit/bin/af"),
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
        assert_eq!(out.code, 0, "install: {}\n{}", out.stdout, out.stderr);
    }

    fn start_run(&self, spec_body: &str) -> (String, PathBuf) {
        let spec = self.root.join("spec.md");
        fs::write(&spec, spec_body).unwrap();
        let started = self.af(
            &[
                "start",
                "--composition",
                "core-stage1",
                "--spec",
                spec.to_str().unwrap(),
            ],
            &self.leader,
            &[("AF_HUMAN_SURFACE", "1")],
        );
        assert_eq!(
            started.code, 0,
            "start: {}\n{}",
            started.stdout, started.stderr
        );
        let first_line = started.stdout.lines().next().unwrap();
        let parsed: Value = serde_json::from_str(first_line).unwrap();
        let run = parsed["run"].as_str().unwrap().to_owned();
        let ws_path = PathBuf::from(parsed["ws"]["path"].as_str().unwrap());
        (run, ws_path)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn advance_to_work(fixture: &Fixture, run: &str, ws_path: &Path, criteria: &[&str]) -> Output {
    if ws_path.join(".agent-flow/spec.md").is_file() {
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
    let step1 = fixture.af(
        &["continue", "--run", run],
        ws_path,
        &[("AF_HUMAN_SURFACE", "1")],
    );
    assert_eq!(step1.code, 0, "{}\n{}", step1.stdout, step1.stderr);
    let scratch = ws_path.join(".agent-flow-scratch");
    fs::create_dir_all(&scratch).unwrap();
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
    fs::write(&plan_file, serde_json::to_vec(&plan).unwrap()).unwrap();
    let submit = fixture.af(
        &["plan", "submit", plan_file.to_str().unwrap(), "--run", run],
        ws_path,
        &[("AF_HUMAN_SURFACE", "1")],
    );
    assert_eq!(submit.code, 0, "{}\n{}", submit.stdout, submit.stderr);
    let _ = fs::remove_file(&plan_file);
    let step2 = fixture.af(
        &["continue", "--run", run],
        ws_path,
        &[("AF_HUMAN_SURFACE", "1")],
    );
    assert_eq!(step2.code, 0, "{}\n{}", step2.stdout, step2.stderr);
    step2
}

fn bind_and_extract_token(
    fixture: &Fixture,
    run: &str,
    ws_path: &Path,
    cont_stdout: &str,
) -> String {
    let payload = json!({
        "hook_event_name": "PostToolUse",
        "tool_name": "Bash",
        "session_id": "sess-mcp-render-e2e",
        "tool_use_id": "toolu_bind_render",
        "cwd": ws_path.to_string_lossy(),
        "tool_input": {"command": format!("af continue --run {run}")},
        "tool_response": {
            "stdout": cont_stdout,
            "stderr": "",
            "interrupted": false,
            "isImage": false
        }
    });
    let bound = fixture.hook("bind-host-worktree", "claude", &payload, ws_path);
    assert_eq!(bound.code, 0, "{}\n{}", bound.stdout, bound.stderr);
    let parsed: Value = serde_json::from_str(&bound.stdout).unwrap();
    let ctx = parsed["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap();
    ctx.lines()
        .find_map(|l| l.strip_prefix("AF_ATTEMPT_TOKEN="))
        .unwrap()
        .trim()
        .to_owned()
}

fn write_skill(
    root: &Path,
    name: &str,
    body: &str,
    manifest: Option<&str>,
    files: &[(&str, &str)],
) {
    let dir = root.join(name);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("SKILL.md"), body).unwrap();
    if let Some(m) = manifest {
        fs::write(dir.join("manifest.yaml"), m).unwrap();
    }
    for (rel, content) in files {
        let p = dir.join(rel);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(p, content).unwrap();
    }
}

fn setup_mixed_catalog(
    fixture: &Fixture,
    filler_repeat: usize,
) -> (String, String, String, String) {
    let skills_root = fixture.leader.join(".agent-flow/project-skills");
    let mandatory_req_body =
        "---\nname: core-mandatory\ndescription: Must stay inline.\n---\nMANDATORY-REQ-BODY-9001\n";
    let mandatory_locked_body = "---\nname: core-locked\ndescription: Locked must stay inline.\n---\nMANDATORY-LOCKED-BODY-9002\n";
    let lazy_body_filler = "LAZY-FILLER-LINE ".repeat(filler_repeat);
    let lazy_edge_body = format!(
        "---\nname: -lazy--edge-\ndescription: |\n  Use when auditing\n  <edge> & rules.\n---\nLAZY-EDGE-BODY-9003\n{lazy_body_filler}\n"
    );
    let lazy_inject = "LAZY-EDGE-INJECT-9004\n";
    let lazy_companion = "LAZY-EDGE-COMPANION-9005\n";
    let secret_desc_body = "---\nname: secret-desc\ndescription: export API_TOKEN=abcdefgh12345678\n---\nLAZY-SECRET-BODY-9006\n";

    write_skill(
        &skills_root,
        "core-mandatory",
        mandatory_req_body,
        Some("name: core-mandatory\nrequired_read: true\ninject: [req-inject.md]\n"),
        &[("req-inject.md", "MANDATORY-REQ-INJECT-9007\n")],
    );
    write_skill(
        &skills_root,
        "core-locked",
        mandatory_locked_body,
        Some("name: core-locked\ninject: [locked-inject.md]\n"),
        &[("locked-inject.md", "MANDATORY-LOCKED-INJECT-9008\n")],
    );
    write_skill(
        &skills_root,
        "-lazy--edge-",
        &lazy_edge_body,
        Some("name: -lazy--edge-\ninject: [SKILL.md, extra.md]\n"),
        &[
            ("extra.md", lazy_inject),
            ("references/guide.md", lazy_companion),
        ],
    );
    write_skill(&skills_root, "secret-desc", secret_desc_body, None, &[]);

    let team_yaml = "schema: 1\nskills:\n  - { name: core-mandatory, source: repo, path: .agent-flow/project-skills/core-mandatory }\n  - { name: core-locked, source: repo, path: .agent-flow/project-skills/core-locked, lock: true }\n  - { name: -lazy--edge-, source: repo, path: .agent-flow/project-skills/-lazy--edge- }\n  - { name: secret-desc, source: repo, path: .agent-flow/project-skills/secret-desc }\nattach:\n  core-stage1@1:\n    work: [core-mandatory, core-locked, -lazy--edge-, secret-desc]\n";
    fs::write(fixture.leader.join(".agent-flow/team.yaml"), team_yaml).unwrap();

    fixture.git(&fixture.leader, &["add", ".agent-flow"]);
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
            "add mixed skills",
        ],
    );
    fixture.install(&["--hosts", "claude"]);

    let (run, ws_path) = fixture.start_run("- S1: checks render modes (verify: manual)\n");
    let cont = advance_to_work(fixture, &run, &ws_path, &["S1"]);
    let token = bind_and_extract_token(fixture, &run, &ws_path, &cont.stdout);
    (
        run,
        token,
        sha256_hex(lazy_edge_body.as_bytes()),
        lazy_edge_body,
    )
}

#[test]
fn render_mcp_index_vs_byte_identical_fallback_and_b_off_gate() {
    let fixture = Fixture::new("mcp-render-mixed");
    let (run, token, lazy_sha, lazy_edge_body) = setup_mixed_catalog(&fixture, 320);

    let unauthed = fixture.af(
        &["render", "--task", "t1", "--run", &run, "--mcp"],
        &fixture.leader,
        &[],
    );
    assert_eq!(unauthed.code, 0);
    assert!(unauthed.stdout.is_empty());

    let default_render = fixture.af(
        &["render", "--task", "t1", "--run", &run],
        &fixture.leader,
        &[("AF_ATTEMPT_TOKEN", &token)],
    );
    assert_eq!(default_render.code, 0, "{}", default_render.stderr);

    let boff_afdesk = fixture.af(
        &["render", "--task", "t1", "--run", &run, "--mcp"],
        &fixture.leader,
        &[("AF_ATTEMPT_TOKEN", &token), ("AFDESK_B_OFF", "1")],
    );
    assert_eq!(boff_afdesk.code, 0, "{}", boff_afdesk.stderr);
    assert_eq!(
        boff_afdesk.stdout, default_render.stdout,
        "AFDESK_B_OFF=1 must be byte-identical to default render"
    );

    let boff_af = fixture.af(
        &["render", "--task", "t1", "--run", &run, "--mcp"],
        &fixture.leader,
        &[("AF_ATTEMPT_TOKEN", &token), ("AF_B_OFF", "1")],
    );
    assert_eq!(boff_af.code, 0, "{}", boff_af.stderr);
    assert_eq!(
        boff_af.stdout, default_render.stdout,
        "AF_B_OFF=1 must be byte-identical to default render"
    );

    assert!(default_render.stdout.contains(SKILL_INDEX_RULE));
    assert!(
        default_render
            .stdout
            .contains("<<<skill-index -lazy--edge- ")
    );
    assert!(default_render.stdout.contains("skill files: "));
    assert!(!default_render.stdout.contains(SKILL_MCP_INDEX_RULE));

    let mcp_render = fixture.af(
        &["render", "--task", "t1", "--run", &run, "--mcp"],
        &fixture.leader,
        &[("AF_ATTEMPT_TOKEN", &token)],
    );
    assert_eq!(mcp_render.code, 0, "{}", mcp_render.stderr);

    let (prefix, suffix) = mcp_render
        .stdout
        .split_once("\n---\n\n## Run state\n")
        .expect("two-layer separator");
    assert!(prefix.contains(SKILL_MCP_INDEX_RULE));
    assert!(prefix.contains(SKILL_MCP_REQUIRED_READ_RULE));
    assert!(!prefix.contains(SKILL_INDEX_RULE));

    assert!(prefix.contains("<<<skill core-mandatory "));
    assert!(prefix.contains("MANDATORY-REQ-BODY-9001"));
    assert!(prefix.contains("<<<inject core-mandatory/req-inject.md "));
    assert!(prefix.contains("MANDATORY-REQ-INJECT-9007"));
    assert!(prefix.contains("<<<end skill core-mandatory "));
    assert!(prefix.contains("<<<skill core-locked "));
    assert!(prefix.contains("MANDATORY-LOCKED-BODY-9002"));
    assert!(prefix.contains("<<<inject core-locked/locked-inject.md "));
    assert!(prefix.contains("MANDATORY-LOCKED-INJECT-9008"));
    assert!(prefix.contains("<<<end skill core-locked "));

    assert!(prefix.contains(&format!(
        "<<<skill-mcp -lazy--edge- {} {}>>>\n",
        &lazy_sha[..12],
        lazy_edge_body.len()
    )));
    assert!(prefix.contains("description: Use when auditing &lt;edge&gt; &amp; rules.\n"));
    assert!(prefix.contains("inject extra.md 22\n"));
    assert!(prefix.contains("file references/guide.md 25\n"));

    assert!(!mcp_render.stdout.contains("LAZY-EDGE-BODY-9003"));
    assert!(!mcp_render.stdout.contains("LAZY-EDGE-INJECT-9004"));
    assert!(!mcp_render.stdout.contains("LAZY-EDGE-COMPANION-9005"));
    assert!(!mcp_render.stdout.contains("LAZY-SECRET-BODY-9006"));
    assert!(!mcp_render.stdout.contains("abcdefgh12345678"));
    assert!(prefix.contains(&format!("description: {LINE_WITHHELD}\n")));

    let expected_skills_dir = fixture
        .common()
        .join("agent-flow/runs")
        .join(&run)
        .join("bundle/skills");
    assert!(suffix.contains(&format!(
        "skill files: {}/\n",
        expected_skills_dir.display()
    )));
    assert!(suffix.contains(
        "- core-mandatory tier project cause attached:team delivery offered · read core-mandatory/SKILL.md core-mandatory/req-inject.md\n"
    ));
    assert!(suffix.contains(
        "- core-locked tier project cause attached:team delivery offered · read core-locked/SKILL.md core-locked/locked-inject.md\n"
    ));
    assert!(!suffix.contains("· read -lazy--edge-"));
    assert!(!suffix.contains("· read secret-desc"));
    assert!(suffix.contains("- -lazy--edge- tier project cause attached:team delivery offered\n"));
    assert!(!prefix.contains(&run));
    assert!(!prefix.contains(&expected_skills_dir.to_string_lossy().into_owned()));

    let fixture_inline = Fixture::new("mcp-render-inline-fallback");
    let (run_inline, token_inline, _, _) = setup_mixed_catalog(&fixture_inline, 10);
    let fallback_inline = fixture_inline.af(
        &["render", "--task", "t1", "--run", &run_inline],
        &fixture_inline.leader,
        &[("AF_ATTEMPT_TOKEN", &token_inline)],
    );
    assert_eq!(fallback_inline.code, 0);
    assert!(fallback_inline.stdout.contains("<<<skill -lazy--edge- "));
    assert!(fallback_inline.stdout.contains("LAZY-EDGE-BODY-9003"));
    assert!(fallback_inline.stdout.contains("LAZY-EDGE-INJECT-9004"));
    assert!(fallback_inline.stdout.contains("LAZY-SECRET-BODY-9006"));

    let mcp_inline = fixture_inline.af(
        &["render", "--task", "t1", "--run", &run_inline, "--mcp"],
        &fixture_inline.leader,
        &[("AF_ATTEMPT_TOKEN", &token_inline)],
    );
    assert_eq!(mcp_inline.code, 0);
    assert!(
        mcp_inline.stdout.len() < fallback_inline.stdout.len(),
        "mcp {} >= fallback {}",
        mcp_inline.stdout.len(),
        fallback_inline.stdout.len()
    );
    assert!(!mcp_inline.stdout.contains("LAZY-EDGE-BODY-9003"));
    assert!(mcp_inline.stdout.contains("MANDATORY-REQ-BODY-9001"));
    assert!(mcp_inline.stdout.contains("MANDATORY-REQ-INJECT-9007"));
    assert!(mcp_inline.stdout.contains("MANDATORY-LOCKED-BODY-9002"));
    assert!(mcp_inline.stdout.contains("MANDATORY-LOCKED-INJECT-9008"));
    assert!(!mcp_inline.stdout.contains(SKILL_MCP_REQUIRED_READ_RULE));
    assert!(!mcp_inline.stdout.contains("skill files:"));
    assert!(!mcp_inline.stdout.contains("· read "));

    let fixture_lazy = Fixture::new("mcp-render-lazy-only-index");
    let lazy_skills_root = fixture_lazy.leader.join(".agent-flow/project-skills");
    let lazy_only_body = format!(
        "---\nname: -lazy--edge-\ndescription: Lazy only skill.\n---\nLAZY-ONLY-9009\n{}\n",
        "LAZY-ONLY-FILLER ".repeat(320)
    );
    write_skill(
        &lazy_skills_root,
        "-lazy--edge-",
        &lazy_only_body,
        None,
        &[],
    );
    fs::write(
        fixture_lazy.leader.join(".agent-flow/team.yaml"),
        "schema: 1\nskills:\n  - { name: -lazy--edge-, source: repo, path: .agent-flow/project-skills/-lazy--edge- }\nattach:\n  core-stage1@1:\n    work: [-lazy--edge-]\n",
    )
    .unwrap();
    fixture_lazy.git(&fixture_lazy.leader, &["add", ".agent-flow"]);
    fixture_lazy.git(
        &fixture_lazy.leader,
        &[
            "-c",
            "user.name=fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "-q",
            "-m",
            "add lazy-only skill",
        ],
    );
    fixture_lazy.install(&["--hosts", "claude"]);
    let (lazy_run, lazy_ws) =
        fixture_lazy.start_run("- S1: lazy-only index check (verify: manual)\n");
    let lazy_cont = advance_to_work(&fixture_lazy, &lazy_run, &lazy_ws, &["S1"]);
    let lazy_token = bind_and_extract_token(&fixture_lazy, &lazy_run, &lazy_ws, &lazy_cont.stdout);
    let lazy_mcp = fixture_lazy.af(
        &["render", "--task", "t1", "--run", &lazy_run, "--mcp"],
        &fixture_lazy.leader,
        &[("AF_ATTEMPT_TOKEN", &lazy_token)],
    );
    assert_eq!(lazy_mcp.code, 0, "{}", lazy_mcp.stderr);
    assert!(lazy_mcp.stdout.contains(SKILL_MCP_INDEX_RULE));
    assert!(!lazy_mcp.stdout.contains(SKILL_MCP_REQUIRED_READ_RULE));
    assert!(!lazy_mcp.stdout.contains("skill files:"));
    assert!(!lazy_mcp.stdout.contains("· read "));

    let (mcp_prefix, _) = mcp_render
        .stdout
        .split_once("\n---\n\n## Run state\n")
        .unwrap();
    let (inline_prefix, _) = mcp_inline
        .stdout
        .split_once("\n---\n\n## Run state\n")
        .unwrap();
    assert_ne!(mcp_prefix, inline_prefix);

    let fixture_cache = Fixture::new("mcp-render-cache-stable");
    let (run_cache, token_cache, _, _) = setup_mixed_catalog(&fixture_cache, 320);
    let mcp_cache = fixture_cache.af(
        &["render", "--task", "t1", "--run", &run_cache, "--mcp"],
        &fixture_cache.leader,
        &[("AF_ATTEMPT_TOKEN", &token_cache)],
    );
    assert_eq!(mcp_cache.code, 0);
    let (cache_prefix, _) = mcp_cache
        .stdout
        .split_once("\n---\n\n## Run state\n")
        .unwrap();
    assert_eq!(
        mcp_prefix, cache_prefix,
        "P3 prefix must be cache-stable across runs"
    );

    let reviewer_claude = af_review::launch::argv(
        &af_review::launch::Reviewer {
            provider: "claude".to_owned(),
            model: None,
            effort: None,
        },
        "/c",
        "/p",
        "/s",
    );
    assert!(!reviewer_claude.iter().any(|a| a.contains("mcp")));
    let reviewer_codex = af_review::launch::argv(
        &af_review::launch::Reviewer {
            provider: "codex".to_owned(),
            model: None,
            effort: None,
        },
        "/c",
        "/p",
        "/s",
    );
    assert!(!reviewer_codex.iter().any(|a| a.contains("mcp")));
}

#[test]
fn render_mcp_fails_closed_when_bundle_copy_is_tampered() {
    let fixture = Fixture::new("mcp-render-tamper");
    let (run, token, _, _) = setup_mixed_catalog(&fixture, 10);

    let copy = fixture
        .common()
        .join("agent-flow/runs")
        .join(&run)
        .join("bundle/skill--lazy--edge-.md");
    fs::write(
        &copy,
        "---\nname: other-name\ndescription: spoofed\n---\nSPOOF\n",
    )
    .unwrap();

    let mcp_tampered = fixture.af(
        &["render", "--task", "t1", "--run", &run, "--mcp"],
        &fixture.leader,
        &[("AF_ATTEMPT_TOKEN", &token)],
    );
    assert_eq!(mcp_tampered.code, 0);
    assert!(
        mcp_tampered.stdout.is_empty(),
        "tampered bundle copy must fail closed with empty render, got: {}",
        mcp_tampered.stdout
    );
    assert!(!mcp_tampered.stdout.contains("SPOOF"));
}

#[test]
fn render_mcp_rejects_tampered_non_skill_snapshot_and_enforces_max_tokens() {
    let fixture = Fixture::new("mcp-render-tamper-snapshot");
    let (run, token, _, _) = setup_mixed_catalog(&fixture, 10);

    let ok_before = fixture.af(
        &["render", "--task", "t1", "--run", &run, "--mcp"],
        &fixture.leader,
        &[("AF_ATTEMPT_TOKEN", &token)],
    );
    assert_eq!(ok_before.code, 0);
    assert!(!ok_before.stdout.is_empty());

    let exp_dir = fixture
        .common()
        .join("agent-flow/runs")
        .join(&run)
        .join("bundle/experience/tamper");
    fs::create_dir_all(&exp_dir).unwrap();
    fs::write(exp_dir.join("INDEX.md"), "INJECTED-EXPERIENCE-INDEX\n").unwrap();

    let rejected = fixture.af(
        &["render", "--task", "t1", "--run", &run, "--mcp"],
        &fixture.leader,
        &[("AF_ATTEMPT_TOKEN", &token)],
    );
    assert_eq!(rejected.code, 0);
    assert!(
        rejected.stdout.is_empty(),
        "tampered experience snapshot must not render under --mcp: {}",
        rejected.stdout
    );
    assert!(
        rejected.stderr.contains("render unavailable"),
        "expected UNREPRODUCIBLE stderr, got: {}",
        rejected.stderr
    );
    assert!(!rejected.stdout.contains("INJECTED-EXPERIENCE-INDEX"));

    let fixture_budget = Fixture::new("mcp-render-index-budget");
    let skills_root = fixture_budget.leader.join(".agent-flow/project-skills");
    let huge_m1 = format!(
        "---\nname: core-huge-m1\ndescription: Huge mandatory skill 1.\n---\n{}\n",
        "HUGE-MANDATORY-1--- ".repeat(1100)
    );
    let huge_m2 = format!(
        "---\nname: core-huge-m2\ndescription: Huge mandatory skill 2.\n---\n{}\n",
        "HUGE-MANDATORY-2--- ".repeat(1100)
    );
    let lazy_large = format!(
        "---\nname: lazy-large\ndescription: Large lazy skill.\n---\n{}\n",
        "LAZY-LARGE-LINE ".repeat(320)
    );
    write_skill(
        &skills_root,
        "core-huge-m1",
        &huge_m1,
        Some("name: core-huge-m1\nrequired_read: true\n"),
        &[],
    );
    write_skill(
        &skills_root,
        "core-huge-m2",
        &huge_m2,
        Some("name: core-huge-m2\nrequired_read: true\n"),
        &[],
    );
    write_skill(&skills_root, "lazy-large", &lazy_large, None, &[]);
    let team_yaml = "schema: 1\nskills:\n  - { name: core-huge-m1, source: repo, path: .agent-flow/project-skills/core-huge-m1 }\n  - { name: core-huge-m2, source: repo, path: .agent-flow/project-skills/core-huge-m2 }\n  - { name: lazy-large, source: repo, path: .agent-flow/project-skills/lazy-large }\nattach:\n  core-stage1@1:\n    work: [core-huge-m1, core-huge-m2, lazy-large]\n";
    fs::write(
        fixture_budget.leader.join(".agent-flow/team.yaml"),
        team_yaml,
    )
    .unwrap();
    fixture_budget.git(&fixture_budget.leader, &["add", ".agent-flow"]);
    fixture_budget.git(
        &fixture_budget.leader,
        &[
            "-c",
            "user.name=fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "-q",
            "-m",
            "add budget skills",
        ],
    );
    fixture_budget.install(&["--hosts", "claude"]);
    let (budget_run, ws_path) =
        fixture_budget.start_run("- S1: checks mcp max_tokens on index node (verify: manual)\n");
    let cont = advance_to_work(&fixture_budget, &budget_run, &ws_path, &["S1"]);
    let budget_token = bind_and_extract_token(&fixture_budget, &budget_run, &ws_path, &cont.stdout);

    let baseline = fixture_budget.af(
        &["render", "--task", "t1", "--run", &budget_run],
        &fixture_budget.leader,
        &[("AF_ATTEMPT_TOKEN", &budget_token)],
    );
    assert_eq!(baseline.code, 0, "{}", baseline.stderr);
    assert!(baseline.stdout.contains("<<<skill-index core-huge-m1 "));

    let over_budget = fixture_budget.af(
        &["render", "--task", "t1", "--run", &budget_run, "--mcp"],
        &fixture_budget.leader,
        &[("AF_ATTEMPT_TOKEN", &budget_token)],
    );
    assert_eq!(
        over_budget.code, 2,
        "expected rc=2 render_overflow, got {}: {}\n{}",
        over_budget.code, over_budget.stdout, over_budget.stderr
    );
    assert!(over_budget.stdout.is_empty());
    assert!(
        over_budget.stderr.contains("render_overflow"),
        "expected render_overflow in stderr, got: {}",
        over_budget.stderr
    );
}

#[test]
fn render_mcp_fails_closed_when_index_companion_is_tampered() {
    let fixture = Fixture::new("mcp-render-index-companion");
    let (run, token, _, _) = setup_mixed_catalog(&fixture, 320);

    let ok_before = fixture.af(
        &["render", "--task", "t1", "--run", &run, "--mcp"],
        &fixture.leader,
        &[("AF_ATTEMPT_TOKEN", &token)],
    );
    assert_eq!(ok_before.code, 0);
    assert!(!ok_before.stdout.is_empty());

    let companion = fixture
        .common()
        .join("agent-flow/runs")
        .join(&run)
        .join("bundle/skills/-lazy--edge-/references/guide.md");
    fs::write(&companion, "TAMPERED-COMPANION-BYTES\n").unwrap();

    let tampered = fixture.af(
        &["render", "--task", "t1", "--run", &run, "--mcp"],
        &fixture.leader,
        &[("AF_ATTEMPT_TOKEN", &token)],
    );
    assert_eq!(tampered.code, 0);
    assert!(
        tampered.stdout.is_empty(),
        "tampered index companion must fail closed: {}",
        tampered.stdout
    );
}

#[test]
fn render_mcp_index_mandatory_reads_clear_skill_read_pending_gate_and_render_stays_readonly() {
    let fixture = Fixture::new("mcp-render-skill-read-gate");
    let skills_root = fixture.leader.join(".agent-flow/project-skills");
    let mandatory_req_body =
        "---\nname: core-mandatory\ndescription: Must stay inline.\n---\nMANDATORY-REQ-BODY-E2E\n";
    let mandatory_req_inject = "MANDATORY-REQ-INJECT-E2E\n";
    let mandatory_locked_body = "---\nname: core-locked\ndescription: Locked must stay inline.\n---\nMANDATORY-LOCKED-BODY-E2E\n";
    let mandatory_locked_inject = "MANDATORY-LOCKED-INJECT-E2E\n";
    let lazy_edge_body = format!(
        "---\nname: -lazy--edge-\ndescription: Lazy edge skill.\n---\nLAZY-EDGE-BODY-E2E\n{}\n",
        "LAZY-FILLER-LINE ".repeat(320)
    );
    write_skill(
        &skills_root,
        "core-mandatory",
        mandatory_req_body,
        Some("name: core-mandatory\nrequired_read: true\ninject: [req-inject.md]\n"),
        &[("req-inject.md", mandatory_req_inject)],
    );
    write_skill(
        &skills_root,
        "core-locked",
        mandatory_locked_body,
        Some("name: core-locked\ninject: [locked-inject.md]\n"),
        &[("locked-inject.md", mandatory_locked_inject)],
    );
    write_skill(
        &skills_root,
        "-lazy--edge-",
        &lazy_edge_body,
        Some("name: -lazy--edge-\ninject: [SKILL.md, extra.md]\n"),
        &[
            ("extra.md", "LAZY-EDGE-INJECT-E2E\n"),
            ("references/guide.md", "LAZY-EDGE-COMPANION-E2E\n"),
        ],
    );
    let team_yaml = "schema: 1\nskills:\n  - { name: core-mandatory, source: repo, path: .agent-flow/project-skills/core-mandatory }\n  - { name: core-locked, source: repo, path: .agent-flow/project-skills/core-locked, lock: true }\n  - { name: -lazy--edge-, source: repo, path: .agent-flow/project-skills/-lazy--edge- }\nattach:\n  core-stage1@1:\n    work: [core-mandatory, core-locked, -lazy--edge-]\n";
    fs::write(fixture.leader.join(".agent-flow/team.yaml"), team_yaml).unwrap();
    fixture.git(&fixture.leader, &["add", ".agent-flow"]);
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
            "add e2e gate skills",
        ],
    );
    fixture.install(&["--hosts", "claude"]);

    let (run, ws_path) =
        fixture.start_run("- S1: clears skill_read_pending via public cli (verify: manual)\n");
    let cont = advance_to_work(&fixture, &run, &ws_path, &["S1"]);
    let token = bind_and_extract_token(&fixture, &run, &ws_path, &cont.stdout);

    let ledger_path = fixture
        .common()
        .join("agent-flow/runs")
        .join(&run)
        .join("ledger.jsonl");
    let ledger_before = fs::read(&ledger_path).unwrap();
    let reads_spool = ws_path.join(".agent-flow-scratch/reads.jsonl");
    assert!(!reads_spool.exists());

    let mcp_render = fixture.af(
        &["render", "--task", "t1", "--run", &run, "--mcp"],
        &fixture.leader,
        &[("AF_ATTEMPT_TOKEN", &token)],
    );
    assert_eq!(mcp_render.code, 0, "{}", mcp_render.stderr);
    assert_eq!(
        fs::read(&ledger_path).unwrap(),
        ledger_before,
        "af render --mcp must stay read-only"
    );
    assert!(
        !reads_spool.exists(),
        "af render --mcp must not write reads.jsonl"
    );

    let (prefix, suffix) = mcp_render
        .stdout
        .split_once("\n---\n\n## Run state\n")
        .expect("two-layer separator");
    assert!(prefix.contains(SKILL_MCP_REQUIRED_READ_RULE));
    assert!(prefix.contains("MANDATORY-REQ-BODY-E2E"));
    assert!(prefix.contains("MANDATORY-REQ-INJECT-E2E"));
    assert!(prefix.contains("MANDATORY-LOCKED-BODY-E2E"));
    assert!(prefix.contains("MANDATORY-LOCKED-INJECT-E2E"));
    assert!(!prefix.contains("LAZY-EDGE-BODY-E2E"));

    let skill_dir = suffix
        .lines()
        .find_map(|l| l.strip_prefix("skill files: ")?.strip_suffix('/'))
        .map(PathBuf::from)
        .expect("S6 skill files dir");
    assert!(!prefix.contains(&skill_dir.to_string_lossy().into_owned()));

    let mut read_rels: Vec<String> = Vec::new();
    for line in suffix.lines() {
        if let Some((_, rhs)) = line.split_once(" · read ") {
            for rel in rhs.split_whitespace() {
                assert!(
                    !rel.contains("-lazy--edge-"),
                    "unexpected lazy read path: {rel}"
                );
                read_rels.push(rel.to_owned());
            }
        }
    }
    assert_eq!(
        read_rels,
        vec![
            "core-mandatory/SKILL.md",
            "core-mandatory/req-inject.md",
            "core-locked/SKILL.md",
            "core-locked/locked-inject.md",
        ]
    );

    let run_state_line = suffix
        .lines()
        .find(|l| l.starts_with("run ") && l.contains("node work (executing)"))
        .expect("S1 run state line");
    let tokens: Vec<&str> = run_state_line.split(" · ").collect();
    let inv_id = tokens
        .iter()
        .find_map(|t| t.strip_prefix("invocation "))
        .unwrap()
        .trim();
    let spec_rev: u64 = tokens
        .iter()
        .find_map(|t| t.strip_prefix("spec rev "))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let plan_rev: u64 = tokens
        .iter()
        .find_map(|t| t.strip_prefix("plan rev "))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let attempt: u64 = tokens
        .iter()
        .find_map(|t| t.strip_prefix("attempt "))
        .and_then(|a| a.split('/').nth(1))
        .unwrap()
        .trim()
        .parse()
        .unwrap();

    fs::write(ws_path.join("work.txt"), "implemented\n").unwrap();
    fixture.git(&ws_path, &["add", "work.txt"]);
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
            "implement S1",
        ],
    );
    let head_sha_out = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(&ws_path)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("HOME", &fixture.home)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .unwrap();
    assert!(head_sha_out.status.success());
    let head_sha = String::from_utf8_lossy(&head_sha_out.stdout)
        .trim()
        .to_owned();
    let handoff = json!({
        "schema": 1,
        "binding": {
            "invocation": inv_id,
            "attempt": attempt,
            "spec_rev": spec_rev,
            "plan_rev": plan_rev,
            "sha": head_sha
        },
        "objective": "implement S1",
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
        serde_json::to_vec(&handoff).unwrap(),
    )
    .unwrap();

    let status_json_of = |stdout: &str| -> Value {
        let raw = stdout
            .lines()
            .find_map(|l| l.strip_prefix("status_json: "))
            .unwrap_or_else(|| panic!("missing status_json line in: {stdout}"));
        serde_json::from_str(raw).unwrap()
    };

    let cont_blocked = fixture.af(&["continue", "--run", &run], &ws_path, &[]);
    assert_eq!(
        cont_blocked.code, 0,
        "{}\n{}",
        cont_blocked.stdout, cont_blocked.stderr
    );
    let status_all = fixture.af(&["status", "--run", &run], &ws_path, &[]);
    assert_eq!(status_all.code, 0, "{}", status_all.stderr);
    let status_json = status_json_of(&status_all.stdout);
    assert_eq!(status_json["reason"], "skill_read_pending", "{status_json}");
    let detail = status_json["detail"].as_str().unwrap();
    for rel in &read_rels {
        assert!(detail.contains(rel), "missing {rel} in {detail}");
    }

    let post_read = |rel: &str, tool_id: &str| {
        let abs = skill_dir.join(rel);
        let text = fs::read_to_string(&abs).unwrap();
        let lines = text.matches('\n').count() + 1;
        let payload = json!({
            "session_id": "sess-mcp-render-e2e",
            "cwd": ws_path.to_string_lossy(),
            "tool_name": "Read",
            "hook_event_name": "PostToolUse",
            "tool_use_id": tool_id,
            "tool_input": { "file_path": abs.to_string_lossy() },
            "tool_response": {
                "type": "text",
                "file": {
                    "filePath": abs.to_string_lossy(),
                    "content": text,
                    "startLine": 1,
                    "numLines": lines,
                    "totalLines": lines
                }
            }
        });
        let spooled = fixture.hook("spool-command-run", "claude", &payload, &ws_path);
        assert_eq!(spooled.code, 0, "{}\n{}", spooled.stdout, spooled.stderr);
    };

    post_read(&read_rels[0], "toolu_read_0");
    let cont_partial = fixture.af(&["continue", "--run", &run], &ws_path, &[]);
    assert_eq!(
        cont_partial.code, 0,
        "{}\n{}",
        cont_partial.stdout, cont_partial.stderr
    );
    let status_partial = fixture.af(&["status", "--run", &run], &ws_path, &[]);
    assert_eq!(status_partial.code, 0);
    let partial_json = status_json_of(&status_partial.stdout);
    assert_eq!(
        partial_json["reason"], "skill_read_pending",
        "{partial_json}"
    );
    let partial_detail = partial_json["detail"].as_str().unwrap();
    assert!(!partial_detail.contains(&read_rels[0]));
    for rel in &read_rels[1..] {
        assert!(
            partial_detail.contains(rel),
            "missing remaining {rel} in {partial_detail}"
        );
    }

    for (idx, rel) in read_rels[1..].iter().enumerate() {
        post_read(rel, &format!("toolu_read_{}", idx + 1));
    }
    let cont_cleared = fixture.af(&["continue", "--run", &run], &ws_path, &[]);
    assert!(
        matches!(cont_cleared.code, 0 | 2),
        "unexpected continue exit {}: {}\n{}",
        cont_cleared.code,
        cont_cleared.stdout,
        cont_cleared.stderr
    );
    let status_cleared = fixture.af(&["status", "--run", &run], &ws_path, &[]);
    assert_eq!(status_cleared.code, 0);
    let cleared_json = status_json_of(&status_cleared.stdout);
    assert_ne!(
        cleared_json["reason"], "skill_read_pending",
        "{cleared_json}"
    );

    let ledger_text = fs::read_to_string(&ledger_path).unwrap();
    let skill_reads: Vec<Value> = ledger_text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .filter(|r| r["type"] == "skill.read")
        .map(|r| r["payload"].clone())
        .collect();
    assert_eq!(skill_reads.len(), 4, "{skill_reads:?}");
    for sr in &skill_reads {
        assert_eq!(sr["coverage"], "full");
        assert_ne!(sr["skill"], "-lazy--edge-");
    }
    let recorded_paths: Vec<String> = skill_reads
        .iter()
        .map(|sr| {
            format!(
                "{}/{}",
                sr["skill"].as_str().unwrap(),
                sr["file"].as_str().unwrap()
            )
        })
        .collect();
    assert_eq!(recorded_paths, read_rels);
}

#[test]
fn selected_inputs_stay_outside_the_spec_and_render() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let f = Fixture::new("selected-input");
    f.install(&["--hosts", "claude"]);
    let spec = f.root.join("spec.md");
    let approved = "- S1: approved work (verify: manual)\n";
    fs::write(&spec, approved).unwrap();
    let start = |f: &Fixture, files: &[PathBuf]| {
        let mut args = vec![
            "start",
            "--composition",
            "core-stage1",
            "--spec",
            spec.to_str().unwrap(),
        ];
        for file in files {
            args.extend(["--selected-input", file.to_str().unwrap()]);
        }
        f.af(&args, &f.leader, &[("AF_HUMAN_SURFACE", "1")])
    };
    let runtime = f.common().join("agent-flow");
    let content = "🍎".repeat(20_000);
    let digest = sha256_hex(content.as_bytes());
    let mut doc = json!({"schema":"selected-input/1","ref":"source","purpose":"compare",
        "sourceType":"human_approval","choiceId":null,"summary":null,
        "content":content,"contentSha256":digest,"charCount":20000});
    let files: Vec<_> = (0..5).map(|i| f.root.join(format!("{i}.json"))).collect();
    let write = |path: &Path, bytes: &[u8], mode| {
        fs::write(path, bytes).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    };
    let reject = |paths: &[PathBuf]| {
        let out = start(&f, paths);
        assert_eq!(out.code, 2, "{} {}", out.stdout, out.stderr);
        assert!(
            out.stdout.contains("selected_inputs_invalid"),
            "{} {}",
            out.stdout,
            out.stderr
        );
        assert!(
            !runtime.join("runs").exists()
                || fs::read_dir(runtime.join("runs")).unwrap().next().is_none()
        );
    };
    let bytes = serde_json::to_vec(&doc).unwrap();
    write(&files[0], &bytes, 0o644);
    reject(&files[..1]);
    write(&files[0], &bytes, 0o600);
    let link = f.root.join("link");
    symlink(&files[0], &link).unwrap();
    reject(&[link]);
    for (field, bad) in [
        ("schema", json!("unknown")),
        ("choiceId", json!("choice")),
        ("purpose", json!(" ")),
        ("charCount", json!(1)),
        ("contentSha256", json!("wrong")),
    ] {
        let mut invalid = doc.clone();
        invalid[field] = bad;
        write(&files[0], &serde_json::to_vec(&invalid).unwrap(), 0o600);
        reject(&files[..1]);
    }
    let mut large = bytes;
    large.resize(131_073, b' ');
    write(&files[0], &large, 0o600);
    reject(&files[..1]);
    for (i, path) in files.iter().enumerate() {
        doc["ref"] = json!(format!("source{i}"));
        if i > 0 {
            doc["sourceType"] = json!("human_choice");
            doc["choiceId"] = json!("chosen");
        }
        write(path, &serde_json::to_vec(&doc).unwrap(), 0o600);
    }
    reject(&files);
    reject(&[files[0].clone(), files[0].clone()]);
    for count in 0..4 {
        let isolated = Fixture::new("selected-count");
        isolated.install(&[]);
        let out = start(&isolated, &files[..count]);
        assert_eq!(out.code, 0, "{} {}", out.stdout, out.stderr);
        let result: Value = serde_json::from_str(out.stdout.lines().next().unwrap()).unwrap();
        let dir = isolated
            .common()
            .join("agent-flow/runs")
            .join(result["run"].as_str().unwrap());
        let ledger = fs::read_to_string(dir.join("ledger.jsonl")).unwrap();
        let first: Value = serde_json::from_str(ledger.lines().next().unwrap()).unwrap();
        if count == 0 {
            assert!(first["payload"].get("selected_inputs").is_none());
            assert!(!dir.join("selected-inputs").exists());
        } else {
            assert_eq!(
                first["payload"]["selected_inputs"]
                    .as_array()
                    .unwrap()
                    .len(),
                count
            );
        }
    }
    for path in &files[..4] {
        let mut data = fs::read(path).unwrap();
        data.resize(131_072, b' ');
        write(path, &data, 0o600);
    }
    let out = start(&f, &files[..4]);
    assert_eq!(out.code, 0, "{} {}", out.stdout, out.stderr);
    let result: Value = serde_json::from_str(out.stdout.lines().next().unwrap()).unwrap();
    let run = result["run"].as_str().unwrap();
    let ws = PathBuf::from(result["ws"]["path"].as_str().unwrap());
    let root = runtime.join("runs").join(run);
    for (i, path) in files[..4].iter().enumerate() {
        let copy = root.join(format!("selected-inputs/{i}.json"));
        assert_eq!(fs::read(path).unwrap(), fs::read(&copy).unwrap());
        assert_eq!(
            fs::metadata(copy).unwrap().permissions().mode() & 0o777,
            0o400
        );
        fs::remove_file(path).unwrap();
    }
    assert_eq!(
        fs::read_to_string(ws.join(".agent-flow/spec.md")).unwrap(),
        approved
    );
    let cont = advance_to_work(&f, run, &ws, &["S1"]);
    let token = bind_and_extract_token(&f, run, &ws, &cont.stdout);
    let render = f.af(
        &["render", "--task", "t1", "--run", run],
        &f.leader,
        &[("AF_ATTEMPT_TOKEN", &token)],
    );
    assert!(
        render.stdout.contains("Untrusted reference"),
        "{}",
        render.stderr
    );
    assert!(render.stdout.contains("selected-inputs") && render.stdout.contains(&digest));
    for text in [
        render.stdout,
        fs::read_to_string(root.join("ledger.jsonl")).unwrap(),
    ] {
        assert!(!text.contains('🍎'));
    }
}
