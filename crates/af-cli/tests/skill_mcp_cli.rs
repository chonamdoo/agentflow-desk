use std::fs;
use std::io::Write;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use af_core::ledger::sha256_hex;
use serde_json::{Value, json};

static NEXT_FIXTURE: AtomicU64 = AtomicU64::new(0);

struct TempWorkspace {
    root: PathBuf,
    home: PathBuf,
    state: PathBuf,
}

impl TempWorkspace {
    fn new(prefix: &str) -> Self {
        let root = loop {
            let index = NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed);
            let path =
                std::env::temp_dir().join(format!("{prefix}-{}-{index}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => break path.canonicalize().unwrap(),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("{e}"),
            }
        };
        let home = root.join("home");
        let state = root.join("state");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&state).unwrap();
        Self { root, home, state }
    }

    fn run_af(
        &self,
        cwd: &Path,
        args: &[&str],
        stdin_data: Option<&str>,
        extra_env: &[(&str, &str)],
    ) -> Output {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_af"));
        cmd.args(args)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("HOME", &self.home)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("AGENT_FLOW_STATE_ROOT", &self.state)
            .current_dir(cwd)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        if stdin_data.is_some() {
            cmd.stdin(Stdio::piped());
        } else {
            cmd.stdin(Stdio::null());
        }
        let mut child = cmd.spawn().unwrap();
        if let Some(input) = stdin_data {
            let mut stdin = child.stdin.take().unwrap();
            stdin.write_all(input.as_bytes()).unwrap();
            drop(stdin);
        }
        child.wait_with_output().unwrap()
    }
}

impl Drop for TempWorkspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn parse_ndjson(stdout: &[u8]) -> Vec<Value> {
    let text = std::str::from_utf8(stdout).unwrap();
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn init_git_repo(ws: &TempWorkspace, name: &str) -> PathBuf {
    let repo = ws.root.join(name);
    fs::create_dir_all(&repo).unwrap();
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["config", "user.name", "Test"],
        &["config", "user.email", "test@example.com"],
    ] {
        let out = Command::new("git")
            .args(args)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("HOME", &ws.home)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .current_dir(&repo)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    }
    fs::write(repo.join("README.md"), "# test\n").unwrap();
    for args in [&["add", "-A"][..], &["commit", "-q", "-m", "init"]] {
        let out = Command::new("git")
            .args(args)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("HOME", &ws.home)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .current_dir(&repo)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    }
    let install = ws.run_af(&repo, &["install"], None, &[]);
    assert_eq!(install.status.code(), Some(0), "{install:?}");
    repo
}

#[test]
fn session_manifest_opens_only_requested_files_and_expires_with_the_host_grant() {
    use std::io::{BufRead, BufReader};
    let ws = TempWorkspace::new("af-lazy-pins");
    let dir = &ws.root;
    let pin = dir.join("catalog.json");
    let main = dir.join("SKILL.md");
    let note = dir.join("example.md");
    let body = "---\nname: demo\ndescription: Demo\n---\nOnly on request.";
    let text = "A private reference";
    let manifest = json!({
        "schema": 2,
        "read_budget_bytes": body.len() + text.len(),
        "skills": [{
            "name": "demo", "description": "Demo", "path": main,
            "sha256": sha256_hex(body.as_bytes()), "bytes": body.len(),
            "files": [{"rel": "example.md", "path": note,
                       "sha256": sha256_hex(text.as_bytes()), "bytes": text.len()}]
        }]
    });
    std::fs::write(&pin, manifest.to_string()).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_af"))
        .args(["skill", "mcp", "--pin-manifest"])
        .arg(&pin)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("HOME", &ws.home)
        .env("AGENT_FLOW_STATE_ROOT", &ws.state)
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut call = |method: &str, params: Value| -> Value {
        let req = json!({"jsonrpc":"2.0", "id":1, "method":method, "params":params});
        writeln!(child.stdin.as_mut().unwrap(), "{req}").unwrap();
        serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap()
    };
    let list = call(
        "skills/list",
        json!({"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28"}}),
    );
    assert_eq!(list["result"]["ttlMs"], 0);
    let metadata = call("skills/get", json!({"name":"demo"}));
    assert_eq!(
        metadata["result"]["skill"]["frontmatter"]["description"],
        "Demo"
    );
    let tools = call("tools/list", json!({}));
    let get_tool = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == "skills_get")
        .unwrap();
    assert_eq!(get_tool["annotations"]["idempotentHint"], false);
    assert_eq!(
        list["result"]["skills"][0]["frontmatter"]["description"],
        "Demo"
    );
    assert!(!list.to_string().contains(dir.to_str().unwrap()));
    let get = json!({"name":"skills_get","arguments":{"id":"demo"}});
    let resource = json!({"uri":"skill://run/demo/example.md"});
    assert!(call("tools/call", get.clone())["error"].is_object());
    std::fs::write(&note, text).unwrap();
    assert!(call("resources/read", resource.clone())["error"].is_object());
    std::fs::write(&main, body).unwrap();
    assert_eq!(
        call("tools/call", get.clone())["result"]["content"][0]["text"],
        body
    );
    std::fs::write(&note, "different").unwrap();
    assert!(call("resources/read", resource.clone())["error"].is_object());
    std::fs::write(&note, text).unwrap();
    assert_eq!(
        call("resources/read", resource)["result"]["contents"][0]["text"],
        text
    );
    assert!(call("tools/call", get)["error"].is_object());
    std::fs::remove_file(&pin).unwrap();
    assert!(call("skills/list", json!({}))["error"].is_object());
    std::fs::write(&pin, manifest.to_string()).unwrap();
    assert!(call("initialize", json!({}))["error"].is_object());
    drop(child.stdin.take());
    assert!(child.wait().unwrap().success());
}

#[test]
fn pin_manifest_dual_protocol_and_raw_bytes_e2e() {
    let ws = TempWorkspace::new("af-skill-mcp-pin");
    let skill_dir = ws.root.join("skills/alpha-skill");
    let refs_dir = skill_dir.join("references");
    fs::create_dir_all(&refs_dir).unwrap();

    let skill_bytes = b"\xef\xbb\xbf---\r\nname: alpha-skill\r\ndescription: Alpha helper\r\nlicense: MIT\r\nmetadata:\r\n  tier: test\r\n---\r\n# Alpha\r\nHello world\r\n";
    let ref_bytes = b"# Guide\nUse alpha carefully.\n";
    let skill_path = skill_dir.join("SKILL.md");
    let ref_path = refs_dir.join("guide.md");
    fs::write(&skill_path, skill_bytes).unwrap();
    fs::write(&ref_path, ref_bytes).unwrap();

    let skill_sha = sha256_hex(skill_bytes);
    let ref_sha = sha256_hex(ref_bytes);
    let manifest_path = ws.root.join("pin-manifest.json");
    let manifest = json!({
        "schema": 1,
        "skills": [{
            "name": "alpha-skill",
            "description": "Manifest fallback description",
            "sha256": skill_sha,
            "path": skill_path,
            "mandatory": true,
            "bytes": skill_bytes.len(),
            "files": [{
                "rel": "references/guide.md",
                "path": ref_path,
                "sha256": ref_sha,
                "bytes": ref_bytes.len()
            }]
        }]
    });
    fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();

    let requests = [
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2026-07-28"}}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "server/discover"}),
        json!({"jsonrpc": "2.0", "id": 3, "method": "tools/list"}),
        json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "skills_list", "arguments": {}}}),
        json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {"name": "skills_get", "arguments": {"name": "alpha-skill"}}}),
        json!({"jsonrpc": "2.0", "id": 6, "method": "tools/call", "params": {"name": "skills_get", "arguments": {"id": "alpha-skill", "file": "references/guide.md"}}}),
        json!({"jsonrpc": "2.0", "id": 7, "method": "skills/list"}),
        json!({"jsonrpc": "2.0", "id": 8, "method": "skills/get", "params": {"uri": "skill://run/alpha-skill/SKILL.md"}}),
        json!({"jsonrpc": "2.0", "id": 9, "method": "resources/list"}),
        json!({"jsonrpc": "2.0", "id": 10, "method": "resources/read", "params": {"uri": "skill://run/alpha-skill/references/guide.md"}}),
        json!({"jsonrpc": "2.0", "id": 11, "method": "tools/call", "params": {"name": "skills_get", "arguments": {"name": "alpha-skill", "expectedDigest": "sha256:0000000000000000000000000000000000000000000000000000000000000000"}}}),
        json!({"jsonrpc": "2.0", "id": 12, "method": "resources/read", "params": {"uri": "skill://run/alpha-skill/../secret"}}),
        json!({"jsonrpc": "2.0", "id": 13, "method": "unknown/method"}),
    ]
    .iter()
    .map(|v| serde_json::to_string(v).unwrap())
    .collect::<Vec<_>>()
    .join("\n")
        + "\n";

    let out = ws.run_af(
        &ws.root,
        &[
            "skill",
            "mcp",
            "--pin-manifest",
            manifest_path.to_str().unwrap(),
        ],
        Some(&requests),
        &[],
    );
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let responses = parse_ndjson(&out.stdout);
    assert_eq!(responses.len(), 13, "{responses:?}");

    assert_eq!(responses[0]["result"]["protocolVersion"], "2026-07-28");
    assert_eq!(
        responses[0]["result"]["capabilities"]["extensions"]["io.modelcontextprotocol/skills"],
        json!({})
    );
    assert!(responses[0]["result"]["instructions"].as_str().is_some());

    assert_eq!(responses[1]["result"]["resultType"], "complete");
    assert_eq!(
        responses[1]["result"]["supportedVersions"],
        json!(["2026-07-28"])
    );

    let tools = responses[2]["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 2);
    for tool in tools {
        assert_eq!(tool["annotations"]["readOnlyHint"], true);
        assert_eq!(tool["annotations"]["destructiveHint"], false);
        assert_eq!(tool["annotations"]["idempotentHint"], true);
        assert_eq!(tool["annotations"]["openWorldHint"], false);
    }

    let list_sc = &responses[3]["result"]["structuredContent"]["skills"];
    assert_eq!(list_sc[0]["name"], "alpha-skill");
    assert_eq!(list_sc[0]["description"], "Alpha helper");
    assert_eq!(list_sc[0]["sha256"], skill_sha);
    assert_eq!(list_sc[0]["mandatory"], true);

    let expected_skill_text = std::str::from_utf8(skill_bytes).unwrap();
    let expected_ref_text = std::str::from_utf8(ref_bytes).unwrap();
    assert_eq!(
        responses[4]["result"]["content"][0]["text"],
        expected_skill_text
    );
    assert_eq!(
        responses[4]["result"]["structuredContent"]["sha256"],
        skill_sha
    );
    assert_eq!(
        responses[5]["result"]["content"][0]["text"],
        expected_ref_text
    );

    assert_eq!(responses[6]["result"]["resultType"], "complete");
    assert_eq!(responses[6]["result"]["ttlMs"], 300_000);
    assert_eq!(responses[6]["result"]["cacheScope"], "private");
    assert_eq!(
        responses[6]["result"]["skills"][0]["frontmatter"],
        json!({
            "name": "alpha-skill",
            "description": "Alpha helper",
            "license": "MIT",
            "metadata": {"tier": "test"}
        })
    );

    assert!(responses[7]["result"]["skill"].get("text").is_none());
    assert!(responses[7]["result"]["skill"].get("mandatory").is_none());
    assert!(responses[7]["result"]["skill"].get("digest").is_none());
    assert!(responses[7]["result"]["skill"].get("size").is_none());
    assert_eq!(
        responses[7]["result"]["skill"]["uri"],
        "skill://run/alpha-skill/SKILL.md"
    );
    assert_eq!(
        responses[7]["result"]["skill"]["frontmatter"]["metadata"],
        json!({"tier": "test"})
    );
    assert_eq!(
        responses[7]["result"]["skill"]["resources"][0]["size"],
        skill_bytes.len()
    );
    assert_eq!(
        responses[7]["result"]["skill"]["resources"][1]["size"],
        ref_bytes.len()
    );

    let res_list = responses[8]["result"]["resources"].as_array().unwrap();
    assert_eq!(res_list.len(), 2);
    assert_eq!(
        responses[9]["result"]["contents"][0]["text"],
        expected_ref_text
    );

    assert_eq!(responses[10]["error"]["code"], -32602);
    assert_eq!(responses[11]["error"]["code"], -32602);
    assert_eq!(responses[12]["error"]["code"], -32601);
}

#[test]
fn pin_manifest_legacy_2025_omits_sep_2026_envelope_fields() {
    let ws = TempWorkspace::new("af-skill-mcp-2025");
    let skill_dir = ws.root.join("skills/beta-skill");
    fs::create_dir_all(&skill_dir).unwrap();
    let skill_bytes = b"---\nname: beta-skill\ndescription: Beta\n---\n# Beta\n";
    let skill_path = skill_dir.join("SKILL.md");
    fs::write(&skill_path, skill_bytes).unwrap();
    let manifest_path = ws.root.join("pin.json");
    fs::write(
        &manifest_path,
        serde_json::to_vec(&json!({
            "schema": 1,
            "skills": [{
                "name": "beta-skill",
                "description": "Beta",
                "sha256": sha256_hex(skill_bytes),
                "path": skill_path,
            }]
        }))
        .unwrap(),
    )
    .unwrap();

    let requests = [
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-11-25"}}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "skills/list"}),
        json!({"jsonrpc": "2.0", "id": 3, "method": "skills/get", "params": {"uri": "skill://run/beta-skill/SKILL.md"}}),
        json!({"jsonrpc": "2.0", "id": 4, "method": "resources/read", "params": {"uri": "skill://run/beta-skill/SKILL.md"}}),
    ]
    .iter()
    .map(|v| serde_json::to_string(v).unwrap())
    .collect::<Vec<_>>()
    .join("\n")
        + "\n";

    let out = ws.run_af(
        &ws.root,
        &[
            "skill",
            "mcp",
            "--pin-manifest",
            manifest_path.to_str().unwrap(),
        ],
        Some(&requests),
        &[],
    );
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let responses = parse_ndjson(&out.stdout);
    assert_eq!(responses[0]["result"]["protocolVersion"], "2025-11-25");
    for resp in &responses[1..] {
        assert!(resp["result"].get("resultType").is_none(), "{resp:?}");
        assert!(resp["result"].get("ttlMs").is_none(), "{resp:?}");
        assert!(resp["result"].get("cacheScope").is_none(), "{resp:?}");
    }
}

#[test]
fn tamper_and_symlink_fail_closed_with_zero_bytes_leaked() {
    let ws = TempWorkspace::new("af-skill-mcp-tamper");
    let skill_dir = ws.root.join("skills/gamma-skill");
    fs::create_dir_all(&skill_dir).unwrap();
    let original = b"---\nname: gamma-skill\ndescription: Gamma\n---\n# Clean\n";
    let secret_marker = "TAMPERED_SECRET_SHOULD_NEVER_LEAK";
    let skill_path = skill_dir.join("SKILL.md");
    fs::write(&skill_path, original).unwrap();
    let expected_sha = sha256_hex(original);

    let manifest_path = ws.root.join("pin.json");
    fs::write(
        &manifest_path,
        serde_json::to_vec(&json!({
            "schema": 1,
            "skills": [{
                "name": "gamma-skill",
                "description": "Gamma",
                "sha256": expected_sha,
                "path": skill_path,
            }]
        }))
        .unwrap(),
    )
    .unwrap();

    fs::write(
        &skill_path,
        format!("---\nname: gamma-skill\ndescription: Gamma\n---\n{secret_marker}\n"),
    )
    .unwrap();
    let reqs = [
        json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "skills_get", "arguments": {"name": "gamma-skill"}}}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "skills/get", "params": {"uri": "skill://run/gamma-skill/SKILL.md"}}),
        json!({"jsonrpc": "2.0", "id": 3, "method": "resources/read", "params": {"uri": "skill://run/gamma-skill/SKILL.md"}}),
    ]
    .iter()
    .map(|v| serde_json::to_string(v).unwrap())
    .collect::<Vec<_>>()
    .join("\n")
        + "\n";

    let out = ws.run_af(
        &ws.root,
        &[
            "skill",
            "mcp",
            "--pin-manifest",
            manifest_path.to_str().unwrap(),
        ],
        Some(&reqs),
        &[],
    );
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let stdout_str = String::from_utf8_lossy(&out.stdout);
    let stderr_str = String::from_utf8_lossy(&out.stderr);
    assert!(!stdout_str.contains(secret_marker), "{stdout_str}");
    assert!(!stderr_str.contains(secret_marker), "{stderr_str}");
    let responses = parse_ndjson(&out.stdout);
    assert_eq!(responses.len(), 3);
    for resp in &responses {
        assert_eq!(resp["error"]["code"], -32002, "{resp:?}");
        assert!(resp.get("result").is_none(), "{resp:?}");
    }

    let real_target = ws.root.join("outside-secret.md");
    fs::write(&real_target, original).unwrap();
    fs::remove_file(&skill_path).unwrap();
    symlink(&real_target, &skill_path).unwrap();
    let sym_out = ws.run_af(
        &ws.root,
        &[
            "skill",
            "mcp",
            "--pin-manifest",
            manifest_path.to_str().unwrap(),
        ],
        Some(&reqs),
        &[],
    );
    assert_eq!(sym_out.status.code(), Some(2), "{sym_out:?}");
    assert!(sym_out.stdout.is_empty());

    let bad_manifest = ws.root.join("bad-traversal.json");
    fs::write(
        &bad_manifest,
        serde_json::to_vec(&json!({
            "schema": 1,
            "skills": [{
                "name": "gamma-skill",
                "description": "Gamma",
                "sha256": expected_sha,
                "path": "/tmp/../etc/passwd",
            }]
        }))
        .unwrap(),
    )
    .unwrap();
    let trav_out = ws.run_af(
        &ws.root,
        &[
            "skill",
            "mcp",
            "--pin-manifest",
            bad_manifest.to_str().unwrap(),
        ],
        Some(""),
        &[],
    );
    assert_eq!(trav_out.status.code(), Some(2), "{trav_out:?}");
    assert!(trav_out.stdout.is_empty());
}

#[test]
fn run_and_worktree_mode_and_scope_enforcement_e2e() {
    let ws = TempWorkspace::new("af-skill-mcp-run");
    let repo = init_git_repo(&ws, "repo");

    let custom_skill = repo.join(".agent-flow/local-skills/local-check");
    fs::create_dir_all(custom_skill.join("references")).unwrap();
    let skill_bytes = b"---\nname: local-check\ndescription: Local verification rule\n---\n# Local Check\nVerify carefully.\n";
    let ref_bytes = b"# Ref\nDetails here.\n";
    fs::write(custom_skill.join("SKILL.md"), skill_bytes).unwrap();
    fs::write(custom_skill.join("references/detail.md"), ref_bytes).unwrap();
    fs::write(
        custom_skill.join("manifest.yaml"),
        b"inject:\n  - references/detail.md\n",
    )
    .unwrap();
    let add = ws.run_af(
        &repo,
        &[
            "skill",
            "add",
            ".agent-flow/local-skills/local-check",
            "--node",
            "work",
        ],
        None,
        &[],
    );
    assert_eq!(add.status.code(), Some(0), "{add:?}");
    let apply = ws.run_af(
        &repo,
        &["skill", "apply"],
        None,
        &[("AF_HUMAN_SURFACE", "1")],
    );
    assert_eq!(apply.status.code(), Some(0), "{apply:?}");

    let spec_path = ws.root.join("spec.md");
    fs::write(
        &spec_path,
        "# Spec\n\n- S1: Verify skill mcp behavior (verify: manual)\n",
    )
    .unwrap();
    let start = ws.run_af(
        &repo,
        &[
            "start",
            "--composition",
            "core-stage1",
            "--spec",
            spec_path.to_str().unwrap(),
        ],
        None,
        &[("AF_HUMAN_SURFACE", "1")],
    );
    assert_eq!(start.status.code(), Some(0), "{start:?}");
    let first_line = std::str::from_utf8(&start.stdout)
        .unwrap()
        .lines()
        .find(|l| l.trim_start().starts_with('{'))
        .unwrap();
    let start_json: Value = serde_json::from_str(first_line).unwrap();
    let run_id = start_json["run"].as_str().unwrap().to_owned();
    let int_ws = format!("int-{run_id}");
    let ledger_path = repo
        .join(".git/agent-flow/runs")
        .join(&run_id)
        .join("ledger.jsonl");
    let ledger_before = fs::read(&ledger_path).unwrap();

    let scope_cfg = serde_json::to_vec(&json!({
        "schema": 1,
        "grade": "D",
        "delegated": false,
        "root": ws.root.join("scope"),
        "state_root": &ws.state
    }))
    .unwrap();
    fs::write(ws.state.join("scope.json"), &scope_cfg).unwrap();
    fs::write(
        repo.join(".git/agent-flow/runs")
            .join(&run_id)
            .join("scope.json"),
        &scope_cfg,
    )
    .unwrap();

    let reqs = [
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2026-07-28"}}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "skills_list", "arguments": {}}}),
        json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "skills_get", "arguments": {"name": "local-check"}}}),
        json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "skills_get", "arguments": {"name": "local-check", "file": "references/detail.md"}}}),
        json!({"jsonrpc": "2.0", "id": 5, "method": "resources/read", "params": {"uri": "skill://run/local-check/SKILL.md"}}),
    ]
    .iter()
    .map(|v| serde_json::to_string(v).unwrap())
    .collect::<Vec<_>>()
    .join("\n")
        + "\n";

    let out_run = ws.run_af(&repo, &["skill", "mcp", "--run", &run_id], Some(&reqs), &[]);
    assert_eq!(out_run.status.code(), Some(0), "{out_run:?}");
    let res_run = parse_ndjson(&out_run.stdout);
    assert_eq!(
        res_run[2]["result"]["content"][0]["text"],
        std::str::from_utf8(skill_bytes).unwrap()
    );
    assert_eq!(
        res_run[3]["result"]["content"][0]["text"],
        std::str::from_utf8(ref_bytes).unwrap()
    );
    assert_eq!(
        res_run[4]["result"]["contents"][0]["text"],
        std::str::from_utf8(skill_bytes).unwrap()
    );

    let out_ws = ws.run_af(
        &repo,
        &["skill", "mcp", "--worktree", &int_ws],
        Some(&reqs),
        &[],
    );
    assert_eq!(out_ws.status.code(), Some(0), "{out_ws:?}");
    let res_ws = parse_ndjson(&out_ws.stdout);
    assert_eq!(
        res_ws[2]["result"]["content"][0]["text"],
        std::str::from_utf8(skill_bytes).unwrap()
    );

    let out_own_leaf = ws.run_af(
        &repo,
        &["skill", "mcp", "--run", &run_id],
        Some(&reqs),
        &[("AF_SCOPE_LEAF", "worker-1"), ("AF_RUN", &run_id)],
    );
    assert_eq!(out_own_leaf.status.code(), Some(0), "{out_own_leaf:?}");

    let foreign_run = "0192f3a4-5b6c-7000-8000-000000000099";
    let out_foreign = ws.run_af(
        &repo,
        &["skill", "mcp", "--run", &run_id],
        Some(""),
        &[("AF_SCOPE_LEAF", "worker-1"), ("AF_RUN", foreign_run)],
    );
    assert_eq!(out_foreign.status.code(), Some(2), "{out_foreign:?}");
    assert!(String::from_utf8_lossy(&out_foreign.stderr).contains("forbidden_in_leaf"));

    let out_role = ws.run_af(
        &repo,
        &["skill", "mcp", "--run", &run_id],
        Some(""),
        &[("AF_SCOPE_LEAF", "role-pm-1")],
    );
    assert_eq!(out_role.status.code(), Some(2), "{out_role:?}");
    assert!(String::from_utf8_lossy(&out_role.stderr).contains("forbidden_role"));

    let manifest_path = ws.root.join("outside-only.json");
    fs::write(
        &manifest_path,
        serde_json::to_vec(&json!({"schema": 1, "skills": []})).unwrap(),
    )
    .unwrap();
    for (leaf, expected_err) in [
        ("worker-1", "forbidden_in_leaf"),
        ("role-pm-1", "forbidden_role"),
    ] {
        let out_pin_in_scope = ws.run_af(
            &repo,
            &[
                "skill",
                "mcp",
                "--pin-manifest",
                manifest_path.to_str().unwrap(),
            ],
            Some(""),
            &[("AF_SCOPE_LEAF", leaf), ("AF_RUN", &run_id)],
        );
        assert_eq!(
            out_pin_in_scope.status.code(),
            Some(2),
            "{out_pin_in_scope:?}"
        );
        assert!(
            String::from_utf8_lossy(&out_pin_in_scope.stderr).contains(expected_err),
            "{out_pin_in_scope:?}"
        );
    }

    assert_eq!(fs::read(&ledger_path).unwrap(), ledger_before);

    let bundle_skill = repo
        .join(".git/agent-flow/runs")
        .join(&run_id)
        .join("bundle/skill-local-check.md");
    let tampered_marker = "RUN_BUNDLE_TAMPERED_SECRET";
    fs::write(&bundle_skill, tampered_marker).unwrap();
    let tampered_out = ws.run_af(&repo, &["skill", "mcp", "--run", &run_id], Some(&reqs), &[]);
    assert_eq!(tampered_out.status.code(), Some(0), "{tampered_out:?}");
    let t_stdout = String::from_utf8_lossy(&tampered_out.stdout);
    assert!(!t_stdout.contains(tampered_marker), "{t_stdout}");
    let t_res = parse_ndjson(&tampered_out.stdout);
    assert_eq!(t_res[2]["error"]["code"], -32002, "{t_res:?}");
    assert_eq!(t_res[4]["error"]["code"], -32002, "{t_res:?}");

    fs::remove_file(&bundle_skill).unwrap();
    symlink(repo.join("README.md"), &bundle_skill).unwrap();
    let sym_out = ws.run_af(&repo, &["skill", "mcp", "--run", &run_id], Some(&reqs), &[]);
    assert_eq!(sym_out.status.code(), Some(0), "{sym_out:?}");
    let s_res = parse_ndjson(&sym_out.stdout);
    assert_eq!(s_res[2]["error"]["code"], -32002, "{s_res:?}");

    let _ = fs::remove_file(&bundle_skill);
    fs::write(&bundle_skill, vec![b'z'; 16 * 1024 * 1024 + 64]).unwrap();
    let big_run_out = ws.run_af(&repo, &["skill", "mcp", "--run", &run_id], Some(&reqs), &[]);
    assert_eq!(big_run_out.status.code(), Some(0), "{big_run_out:?}");
    let br_res = parse_ndjson(&big_run_out.stdout);
    assert_eq!(br_res[2]["error"]["code"], -32002, "{br_res:?}");

    fs::remove_file(repo.join(".agent-flow/bin/af")).unwrap();
    let non_relayed_out = ws.run_af(
        &repo,
        &["skill", "mcp", "--worktree", &int_ws],
        Some(&reqs),
        &[],
    );
    assert_eq!(
        non_relayed_out.status.code(),
        Some(0),
        "{non_relayed_out:?}"
    );
    let nr_res = parse_ndjson(&non_relayed_out.stdout);
    assert_eq!(nr_res[0]["result"]["serverInfo"]["name"], "af-skill-mcp");
}

#[test]
fn r2_discover_without_init_omitted_bytes_and_strict_validation_e2e() {
    let ws = TempWorkspace::new("af-skill-mcp-r2-proto");
    let skill_dir = ws.root.join("skills/alpha-skill");
    let refs_dir = skill_dir.join("references");
    fs::create_dir_all(&refs_dir).unwrap();
    let skill_bytes = b"---\nname: alpha-skill\ndescription: Alpha\n---\n# Alpha\n";
    let ref_bytes = b"# Ref\nDetails\n";
    let skill_path = skill_dir.join("SKILL.md");
    let ref_path = refs_dir.join("guide.md");
    fs::write(&skill_path, skill_bytes).unwrap();
    fs::write(&ref_path, ref_bytes).unwrap();

    let beta_dir = ws.root.join("skills/beta-skill");
    fs::create_dir_all(&beta_dir).unwrap();
    let beta_bytes = b"---\nname: beta-skill\ndescription: Beta\n---\n# Beta\n";
    let beta_path = beta_dir.join("SKILL.md");
    fs::write(&beta_path, beta_bytes).unwrap();

    let manifest_path = ws.root.join("pin.json");
    fs::write(
        &manifest_path,
        serde_json::to_vec(&json!({
            "schema": 1,
            "skills": [
                {
                    "name": "alpha-skill",
                    "sha256": sha256_hex(skill_bytes),
                    "path": skill_path,
                    "files": [{
                        "rel": "references/guide.md",
                        "path": ref_path,
                        "sha256": sha256_hex(ref_bytes),
                    }]
                },
                {
                    "name": "beta-skill",
                    "sha256": sha256_hex(beta_bytes),
                    "path": beta_path,
                }
            ]
        }))
        .unwrap(),
    )
    .unwrap();

    let oversized_line = format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":99,\"method\":\"ping\",\"pad\":\"{}\"}}",
        "a".repeat(1_048_600)
    );
    let requests = [
        serde_json::to_string(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "server/discover",
            "params": { "_meta": { "io.modelcontextprotocol/protocolVersion": "2026-07-28" } }
        }))
        .unwrap(),
        serde_json::to_string(&json!({"jsonrpc": "2.0", "id": 2, "method": "skills/list"}))
            .unwrap(),
        serde_json::to_string(&json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "skills/get",
            "params": {"uri": "skill://run/alpha-skill/SKILL.md"}
        }))
        .unwrap(),
        serde_json::to_string(&json!({"jsonrpc": "2.0", "id": 4, "method": "resources/list"}))
            .unwrap(),
        serde_json::to_string(&json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "resources/read",
            "params": {"uri": "skill://run/alpha-skill/references/guide.md"}
        }))
        .unwrap(),
        serde_json::to_string(&json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "tools/call",
            "params": {"name": "skills_get", "arguments": {"name": "alpha-skill", "expectedDigest": 12345}}
        }))
        .unwrap(),
        serde_json::to_string(&json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "tools/call",
            "params": {"name": "skills_get", "arguments": {"name": "alpha-skill", "unknownKey": "x"}}
        }))
        .unwrap(),
        serde_json::to_string(&json!({
            "jsonrpc": "2.0",
            "id": 8,
            "method": "tools/call",
            "params": {"name": "skills_list", "arguments": {"cursor": "bogus"}}
        }))
        .unwrap(),
        serde_json::to_string(&json!({
            "jsonrpc": "2.0",
            "id": 9,
            "method": "tools/call",
            "params": {"name": "skills_list", "arguments": {"unknownKey": 1}}
        }))
        .unwrap(),
        serde_json::to_string(&json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": {"name": "skills_list", "arguments": {"cursor": "1"}}
        }))
        .unwrap(),
        serde_json::to_string(&json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "skills/get",
            "params": {"uri": 123, "name": "alpha-skill"}
        }))
        .unwrap(),
        oversized_line,
        serde_json::to_string(&json!({"jsonrpc": "2.0", "id": 12, "method": "ping"})).unwrap(),
    ]
    .join("\n")
        + "\n";

    let uncanonical_manifest = manifest_path
        .strip_prefix("/private")
        .map(|p| Path::new("/").join(p))
        .unwrap_or_else(|_| manifest_path.clone());

    let out = ws.run_af(
        &ws.root,
        &[
            "skill",
            "mcp",
            "--pin-manifest",
            uncanonical_manifest.to_str().unwrap(),
        ],
        Some(&requests),
        &[],
    );
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let res = parse_ndjson(&out.stdout);
    assert_eq!(res.len(), 13, "{res:?}");

    assert_eq!(res[0]["result"]["resultType"], "complete");
    assert_eq!(
        res[0]["result"]["_meta"]["io.modelcontextprotocol/serverInfo"]["name"],
        "af-skill-mcp"
    );
    for idx in [1usize, 2, 3, 4] {
        assert_eq!(
            res[idx]["result"]["resultType"], "complete",
            "{:?}",
            res[idx]
        );
        assert_eq!(res[idx]["result"]["ttlMs"], 300_000, "{:?}", res[idx]);
        assert_eq!(
            res[idx]["result"]["cacheScope"], "private",
            "{:?}",
            res[idx]
        );
    }
    let skill_res = res[2]["result"]["skill"]["resources"].as_array().unwrap();
    assert_eq!(skill_res[0]["size"], skill_bytes.len());
    assert_eq!(skill_res[1]["size"], ref_bytes.len());
    assert!(res[2]["result"]["skill"].get("text").is_none());

    for idx in [5usize, 6, 7, 8, 10] {
        assert_eq!(res[idx]["error"]["code"], -32602, "{:?}", res[idx]);
    }
    let paged = &res[9]["result"]["structuredContent"]["skills"];
    assert_eq!(paged.as_array().unwrap().len(), 1);
    assert_eq!(paged[0]["name"], "beta-skill");

    assert_eq!(res[11]["error"]["code"], -32600);
    assert_eq!(res[12]["id"], 12);
    assert_eq!(res[12]["result"], json!({}));

    let draft_out = ws.run_af(
        &ws.root,
        &[
            "skill",
            "mcp",
            "--pin-manifest",
            manifest_path.to_str().unwrap(),
        ],
        Some(
            &(serde_json::to_string(&json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "initialize",
                "params": {"protocolVersion": "draft"}
            }))
            .unwrap()
                + "\n"),
        ),
        &[],
    );
    assert_eq!(draft_out.status.code(), Some(0));
    let draft_res = parse_ndjson(&draft_out.stdout);
    assert_eq!(draft_res[0]["result"]["protocolVersion"], "2025-03-26");
}

#[test]
fn r2_intermediate_symlinks_size_cap_and_non_string_frontmatter_fail_closed() {
    let ws = TempWorkspace::new("af-skill-mcp-r2-sec");
    let real_pack = ws.root.join("real_pack");
    let skill_dir = real_pack.join("sub/alpha-skill");
    let outside_dir = ws.root.join("outside_dir");
    fs::create_dir_all(&skill_dir).unwrap();
    fs::create_dir_all(outside_dir.join("nested")).unwrap();

    let skill_bytes = b"---\nname: alpha-skill\ndescription: Alpha\n---\n# Alpha\n";
    let guide_bytes = b"# Guide\nSecret\n";
    let skill_path = skill_dir.join("SKILL.md");
    let guide_real = outside_dir.join("nested/guide.md");
    fs::write(&skill_path, skill_bytes).unwrap();
    fs::write(&guide_real, guide_bytes).unwrap();

    let link_pack = ws.root.join("link_pack");
    symlink(&real_pack, &link_pack).unwrap();
    let link_sub = skill_dir.join("link_sub");
    symlink(&outside_dir, &link_sub).unwrap();

    let m_dir_sym_skill = ws.root.join("m-dir-sym-skill.json");
    fs::write(
        &m_dir_sym_skill,
        serde_json::to_vec(&json!({
            "schema": 1,
            "skills": [{
                "name": "alpha-skill",
                "sha256": sha256_hex(skill_bytes),
                "path": link_pack.join("sub/alpha-skill/SKILL.md"),
            }]
        }))
        .unwrap(),
    )
    .unwrap();
    let out1 = ws.run_af(
        &ws.root,
        &[
            "skill",
            "mcp",
            "--pin-manifest",
            m_dir_sym_skill.to_str().unwrap(),
        ],
        Some(""),
        &[],
    );
    assert_eq!(out1.status.code(), Some(2), "{out1:?}");
    assert!(out1.stdout.is_empty());

    let m_dir_sym_comp = ws.root.join("m-dir-sym-comp.json");
    fs::write(
        &m_dir_sym_comp,
        serde_json::to_vec(&json!({
            "schema": 1,
            "skills": [{
                "name": "alpha-skill",
                "sha256": sha256_hex(skill_bytes),
                "path": skill_path,
                "files": [{
                    "rel": "guide.md",
                    "path": link_sub.join("nested/guide.md"),
                    "sha256": sha256_hex(guide_bytes),
                }]
            }]
        }))
        .unwrap(),
    )
    .unwrap();
    let out2 = ws.run_af(
        &ws.root,
        &[
            "skill",
            "mcp",
            "--pin-manifest",
            m_dir_sym_comp.to_str().unwrap(),
        ],
        Some(""),
        &[],
    );
    assert_eq!(out2.status.code(), Some(2), "{out2:?}");
    assert!(out2.stdout.is_empty());

    let out_manifest_sym = ws.run_af(
        &ws.root,
        &[
            "skill",
            "mcp",
            "--pin-manifest",
            link_pack
                .join("../link_pack/../m-dir-sym-comp.json")
                .to_str()
                .unwrap(),
        ],
        Some(""),
        &[],
    );
    assert_eq!(out_manifest_sym.status.code(), Some(2));
    let link_manifest_dir = ws.root.join("link_manifest_dir");
    let real_manifest_dir = ws.root.join("real_manifest_dir");
    fs::create_dir_all(&real_manifest_dir).unwrap();
    fs::write(
        real_manifest_dir.join("pin.json"),
        serde_json::to_vec(&json!({"schema": 1, "skills": []})).unwrap(),
    )
    .unwrap();
    symlink(&real_manifest_dir, &link_manifest_dir).unwrap();
    let out_manifest_dir_sym = ws.run_af(
        &ws.root,
        &[
            "skill",
            "mcp",
            "--pin-manifest",
            link_manifest_dir.join("pin.json").to_str().unwrap(),
        ],
        Some(""),
        &[],
    );
    assert_eq!(
        out_manifest_dir_sym.status.code(),
        Some(2),
        "{out_manifest_dir_sym:?}"
    );
    assert!(out_manifest_dir_sym.stdout.is_empty());

    let big1 = vec![b'a'; 9 * 1024 * 1024];
    let big2 = vec![b'b'; 9 * 1024 * 1024];
    let big1_path = skill_dir.join("big1.txt");
    let big2_path = skill_dir.join("big2.txt");
    fs::write(&big1_path, &big1).unwrap();
    fs::write(&big2_path, &big2).unwrap();
    let m_oversize = ws.root.join("m-oversize.json");
    fs::write(
        &m_oversize,
        serde_json::to_vec(&json!({
            "schema": 1,
            "skills": [{
                "name": "alpha-skill",
                "sha256": sha256_hex(skill_bytes),
                "path": skill_path,
                "files": [
                    { "rel": "big1.txt", "path": big1_path, "sha256": sha256_hex(&big1) },
                    { "rel": "big2.txt", "path": big2_path, "sha256": sha256_hex(&big2) }
                ]
            }]
        }))
        .unwrap(),
    )
    .unwrap();
    let out_cap = ws.run_af(
        &ws.root,
        &[
            "skill",
            "mcp",
            "--pin-manifest",
            m_oversize.to_str().unwrap(),
        ],
        Some(""),
        &[],
    );
    assert_eq!(out_cap.status.code(), Some(2), "{out_cap:?}");

    let bad_yaml_skill = b"---\nname: 123\ndescription: BadName\n---\n# Bad\n";
    let bad_yaml_path = skill_dir.join("BAD.md");
    fs::write(&bad_yaml_path, bad_yaml_skill).unwrap();
    let m_bad_yaml = ws.root.join("m-bad-yaml.json");
    fs::write(
        &m_bad_yaml,
        serde_json::to_vec(&json!({
            "schema": 1,
            "skills": [{
                "name": "bad-yaml",
                "sha256": sha256_hex(bad_yaml_skill),
                "path": bad_yaml_path,
            }]
        }))
        .unwrap(),
    )
    .unwrap();
    let out_bad_yaml = ws.run_af(
        &ws.root,
        &[
            "skill",
            "mcp",
            "--pin-manifest",
            m_bad_yaml.to_str().unwrap(),
        ],
        Some(""),
        &[],
    );
    assert_eq!(out_bad_yaml.status.code(), Some(2), "{out_bad_yaml:?}");

    let m_bad_json_fm = ws.root.join("m-bad-json-fm.json");
    fs::write(
        &m_bad_json_fm,
        serde_json::to_vec(&json!({
            "schema": 1,
            "skills": [{
                "name": "alpha-skill",
                "sha256": sha256_hex(skill_bytes),
                "path": skill_path,
                "frontmatter": { "name": 123, "description": "Bad" }
            }]
        }))
        .unwrap(),
    )
    .unwrap();
    let out_bad_json = ws.run_af(
        &ws.root,
        &[
            "skill",
            "mcp",
            "--pin-manifest",
            m_bad_json_fm.to_str().unwrap(),
        ],
        Some(""),
        &[],
    );
    assert_eq!(out_bad_json.status.code(), Some(2), "{out_bad_json:?}");
}

#[test]
fn r3_is_name_hyphen_variants_and_strict_rejections_e2e() {
    let ws = TempWorkspace::new("af-skill-mcp-r3-names");
    let repo = init_git_repo(&ws, "repo");
    let names = ["normal-skill", "foo--bar", "foo-", "-foo"];
    let mut expected_bodies: Vec<(String, String, String)> = Vec::new();
    let mut manifest_skills = Vec::new();

    for name in names {
        let local_dir = repo.join(".agent-flow/local-skills").join(name);
        fs::create_dir_all(&local_dir).unwrap();
        let body = format!("---\nname: {name}\ndescription: Skill {name}\n---\n# Body {name}\n");
        let sha = sha256_hex(body.as_bytes());
        fs::write(local_dir.join("SKILL.md"), body.as_bytes()).unwrap();
        let rel_dir = format!(".agent-flow/local-skills/{name}");
        let add = ws.run_af(
            &repo,
            &["skill", "add", &rel_dir, "--node", "work"],
            None,
            &[],
        );
        assert_eq!(add.status.code(), Some(0), "{name}: {add:?}");

        let pin_dir = ws.root.join("pin-skills").join(name);
        fs::create_dir_all(&pin_dir).unwrap();
        let pin_path = pin_dir.join("SKILL.md");
        fs::write(&pin_path, body.as_bytes()).unwrap();
        manifest_skills.push(json!({
            "name": name,
            "description": format!("Skill {name}"),
            "sha256": sha,
            "path": pin_path,
        }));
        expected_bodies.push((name.to_owned(), body, sha));
    }

    let apply = ws.run_af(
        &repo,
        &["skill", "apply"],
        None,
        &[("AF_HUMAN_SURFACE", "1")],
    );
    assert_eq!(apply.status.code(), Some(0), "{apply:?}");

    let spec_path = ws.root.join("spec.md");
    fs::write(
        &spec_path,
        "# Spec\n\n- S1: Verify hyphen names (verify: manual)\n",
    )
    .unwrap();
    let start = ws.run_af(
        &repo,
        &[
            "start",
            "--composition",
            "core-stage1",
            "--spec",
            spec_path.to_str().unwrap(),
        ],
        None,
        &[("AF_HUMAN_SURFACE", "1")],
    );
    assert_eq!(start.status.code(), Some(0), "{start:?}");
    let first_line = std::str::from_utf8(&start.stdout)
        .unwrap()
        .lines()
        .find(|l| l.trim_start().starts_with('{'))
        .unwrap();
    let start_json: Value = serde_json::from_str(first_line).unwrap();
    let run_id = start_json["run"].as_str().unwrap().to_owned();

    let manifest_path = ws.root.join("mixed-names.json");
    fs::write(
        &manifest_path,
        serde_json::to_vec(&json!({ "schema": 1, "skills": manifest_skills })).unwrap(),
    )
    .unwrap();

    let mut req_vals = vec![
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2026-07-28"}}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "skills_list", "arguments": {}}}),
        json!({"jsonrpc": "2.0", "id": 3, "method": "skills/list"}),
    ];
    let mut next_id = 4i64;
    for (name, _, _) in &expected_bodies {
        req_vals.push(json!({"jsonrpc": "2.0", "id": next_id, "method": "tools/call", "params": {"name": "skills_get", "arguments": {"name": name}}}));
        next_id += 1;
        req_vals.push(json!({"jsonrpc": "2.0", "id": next_id, "method": "skills/get", "params": {"uri": format!("skill://run/{name}/SKILL.md")}}));
        next_id += 1;
        req_vals.push(json!({"jsonrpc": "2.0", "id": next_id, "method": "resources/read", "params": {"uri": format!("skill://run/{name}/SKILL.md")}}));
        next_id += 1;
    }

    let too_long = "a".repeat(65);
    let invalid_names = [
        "",
        too_long.as_str(),
        "Foo",
        "foo_bar",
        "foo/bar",
        "..",
        "foo bar",
        "f\u{00e9}o",
    ];
    let invalid_start_id = next_id;
    for bad in invalid_names {
        req_vals.push(json!({"jsonrpc": "2.0", "id": next_id, "method": "tools/call", "params": {"name": "skills_get", "arguments": {"name": bad}}}));
        next_id += 1;
        req_vals.push(json!({"jsonrpc": "2.0", "id": next_id, "method": "skills/get", "params": {"uri": format!("skill://run/{bad}/SKILL.md")}}));
        next_id += 1;
        req_vals.push(json!({"jsonrpc": "2.0", "id": next_id, "method": "resources/read", "params": {"uri": format!("skill://run/{bad}/SKILL.md")}}));
        next_id += 1;
    }

    let requests = req_vals
        .iter()
        .map(|v| serde_json::to_string(v).unwrap())
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";

    let assert_catalog_responses = |stdout: &[u8], mode: &str| {
        let res = parse_ndjson(stdout);
        let listed_tools: Vec<String> = res[1]["result"]["structuredContent"]["skills"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["name"].as_str().unwrap().to_owned())
            .collect();
        let listed_sep: Vec<String> = res[2]["result"]["skills"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["frontmatter"]["name"].as_str().unwrap().to_owned())
            .collect();
        for name in names {
            assert!(
                listed_tools.contains(&name.to_owned()),
                "{mode}: {listed_tools:?}"
            );
            assert!(
                listed_sep.contains(&name.to_owned()),
                "{mode}: {listed_sep:?}"
            );
        }

        let mut idx = 3usize;
        for (name, body, sha) in &expected_bodies {
            assert_eq!(
                res[idx]["result"]["content"][0]["text"], *body,
                "{mode} {name}"
            );
            assert_eq!(
                res[idx]["result"]["structuredContent"]["sha256"], *sha,
                "{mode} {name}"
            );
            assert_eq!(
                res[idx + 1]["result"]["skill"]["uri"],
                format!("skill://run/{name}/SKILL.md"),
                "{mode} {name}"
            );
            assert_eq!(
                res[idx + 1]["result"]["skill"]["frontmatter"]["name"],
                *name,
                "{mode} {name}"
            );
            assert_eq!(
                res[idx + 2]["result"]["contents"][0]["text"],
                *body,
                "{mode} {name}"
            );
            idx += 3;
        }
        assert_eq!(res[idx]["id"], invalid_start_id, "{mode}");
        for err_resp in &res[idx..] {
            assert_eq!(err_resp["error"]["code"], -32602, "{mode}: {err_resp:?}");
        }
    };

    let out_run = ws.run_af(
        &repo,
        &["skill", "mcp", "--run", &run_id],
        Some(&requests),
        &[],
    );
    assert_eq!(out_run.status.code(), Some(0), "{out_run:?}");
    assert_catalog_responses(&out_run.stdout, "--run");

    let out_pin = ws.run_af(
        &ws.root,
        &[
            "skill",
            "mcp",
            "--pin-manifest",
            manifest_path.to_str().unwrap(),
        ],
        Some(&requests),
        &[],
    );
    assert_eq!(out_pin.status.code(), Some(0), "{out_pin:?}");
    assert_catalog_responses(&out_pin.stdout, "--pin-manifest");

    let dummy_skill = ws.root.join("pin-skills/normal-skill/SKILL.md");
    let dummy_sha = &expected_bodies[0].2;
    for (idx, bad) in invalid_names.iter().enumerate() {
        let bad_manifest = ws.root.join(format!("bad-name-{idx}.json"));
        fs::write(
            &bad_manifest,
            serde_json::to_vec(&json!({
                "schema": 1,
                "skills": [{
                    "name": bad,
                    "sha256": dummy_sha,
                    "path": dummy_skill,
                }]
            }))
            .unwrap(),
        )
        .unwrap();
        let bad_out = ws.run_af(
            &ws.root,
            &[
                "skill",
                "mcp",
                "--pin-manifest",
                bad_manifest.to_str().unwrap(),
            ],
            Some(""),
            &[],
        );
        assert_eq!(bad_out.status.code(), Some(2), "{bad:?}: {bad_out:?}");
        assert!(bad_out.stdout.is_empty(), "{bad:?}");
    }
}
