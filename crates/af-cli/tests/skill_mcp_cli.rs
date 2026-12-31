use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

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

struct HostState {
    grant: String,
    snap: String,
    count: usize,
    files: BTreeMap<(String, String), (PathBuf, Vec<u8>)>,
    delivered: BTreeSet<String>,
    pending: Option<(String, String, String)>,
    reject_delivered: Option<(String, String)>,
    revoked: bool,
    events: Vec<Value>,
    bad: Vec<String>,
}

struct MockHost {
    key: String,
    dir: PathBuf,
    state: Arc<Mutex<HostState>>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

struct RmFile(PathBuf);
impl Drop for RmFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

struct McpSession(
    Option<Child>,
    Option<ChildStdin>,
    io::Lines<BufReader<ChildStdout>>,
    Option<ChildStderr>,
);
impl McpSession {
    fn spawn(ws: &TempWorkspace, pin: &Path) -> Self {
        let mut c = Command::new(env!("CARGO_BIN_EXE_af"))
            .args(["skill", "mcp", "--pin-manifest"])
            .arg(pin)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("HOME", &ws.home)
            .env("AGENT_FLOW_STATE_ROOT", &ws.state)
            .current_dir(&ws.root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let (stdin, lines, stderr) = (
            c.stdin.take(),
            BufReader::new(c.stdout.take().unwrap()).lines(),
            c.stderr.take(),
        );
        Self(Some(c), stdin, lines, stderr)
    }
    fn try_call(&mut self, method: &str, params: Value) -> Option<Value> {
        let stdin = self.1.as_mut()?;
        writeln!(
            stdin,
            "{}",
            json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params})
        )
        .ok()?;
        stdin.flush().ok()?;
        serde_json::from_str(&self.2.next()?.ok()?).ok()
    }
    fn call(&mut self, method: &str, params: Value) -> Value {
        self.try_call(method, params)
            .unwrap_or_else(|| panic!("mcp closed on {method}"))
    }
    fn finish(mut self) -> (std::process::ExitStatus, String) {
        drop(self.1.take());
        let status = self.0.take().unwrap().wait().unwrap();
        let mut stderr = String::new();
        if let Some(mut pipe) = self.3.take() {
            let _ = pipe.read_to_string(&mut stderr);
        }
        (status, stderr)
    }
}
impl Drop for McpSession {
    fn drop(&mut self) {
        drop(self.1.take());
        if let Some(mut c) = self.0.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

fn fresh_host_dir(mode: Option<u32>) -> (String, PathBuf) {
    let tmp = fs::canonicalize("/tmp").unwrap();
    loop {
        let i = NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed);
        let key =
            sha256_hex(format!("af-v3-{}-{i}", std::process::id()).as_bytes())[..32].to_owned();
        let dir = tmp.join(format!("afskill-{key}"));
        if key.bytes().all(|b| b == b'0') {
            continue;
        }
        let Some(m) = mode else {
            if fs::symlink_metadata(&dir).is_err() {
                return (key, dir);
            }
            continue;
        };
        let mut b = fs::DirBuilder::new();
        b.mode(m);
        match b.create(&dir) {
            Ok(()) => {
                fs::set_permissions(&dir, fs::Permissions::from_mode(m)).unwrap();
                return (key, dir);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => panic!("{e}"),
        }
    }
}

fn v3_skill(name: &str, source: &str, version: &str, path: &Path, body: &[u8]) -> Value {
    json!({"name": name, "description": name, "source": source, "version": version, "path": path, "sha256": sha256_hex(body), "bytes": body.len()})
}

fn v3_manifest(key: &str, snap: &str, budget: usize, skills: Value) -> Vec<u8> {
    serde_json::to_vec(&json!({"schema": 3, "host_key": key, "snapshot_sha256": snap, "read_budget_bytes": budget, "skills": skills})).unwrap()
}

fn handle_host_req(line: &str, state: &Mutex<HostState>) -> bool {
    let Ok(req) = serde_json::from_str::<Value>(line) else {
        state.lock().unwrap().bad.push(format!("json:{line}"));
        return false;
    };
    let mut st = state.lock().unwrap();
    let Some(obj) = req.as_object() else {
        st.bad.push(format!("obj:{line}"));
        return false;
    };
    if st.revoked {
        return false;
    }
    if obj.get("grant").and_then(Value::as_str) != Some(st.grant.as_str()) {
        st.bad.push(format!("grant:{line}"));
        return false;
    }
    let grant = st.grant.clone();
    let op = obj.get("op").and_then(Value::as_str).map(str::to_owned);
    let (mut ok, mut record) = (false, false);
    match op.as_deref() {
        Some("list") => {
            let valid = obj
                .keys()
                .all(|k| matches!(k.as_str(), "grant" | "op" | "cursor" | "limit"))
                && obj.get("limit").and_then(Value::as_u64) == Some(20);
            if !valid {
                st.bad.push(format!("list:{line}"));
            }
            let cursor_ok = match obj.get("cursor") {
                Some(Value::Null) => true,
                Some(Value::String(c)) => c.split_once(':').is_some_and(|(o, s)| {
                    s == st.snap
                        && !o.is_empty()
                        && o.bytes().all(|b| b.is_ascii_digit())
                        && (o.len() == 1 || !o.starts_with('0'))
                        && o.parse::<usize>().is_ok_and(|n| n <= st.count)
                }),
                _ => false,
            };
            ok = valid && cursor_ok;
            record = ok;
        }
        Some("read") | Some("delivered") => {
            let valid = obj
                .keys()
                .all(|k| matches!(k.as_str(), "grant" | "op" | "name" | "rel"));
            let (Some(name), Some(rel)) = (
                obj.get("name").and_then(Value::as_str).map(str::to_owned),
                obj.get("rel").and_then(Value::as_str).map(str::to_owned),
            ) else {
                st.bad.push(format!("params:{line}"));
                return false;
            };
            if !valid {
                st.bad.push(format!("keys:{line}"));
                return false;
            }
            let key = (name, rel);
            if op.as_deref() == Some("read") {
                let Some((target, bytes)) = st.files.remove(&key) else {
                    st.bad.push(format!("file:{line}"));
                    return false;
                };
                if (key.1 != "SKILL.md" && !st.delivered.contains(&key.0)) || target.exists() {
                    st.bad.push(format!("order:{line}"));
                    return false;
                }
                if let Some(p) = target.parent() {
                    fs::create_dir_all(p).unwrap();
                }
                fs::write(&target, &bytes).unwrap();
                st.pending = Some((grant, key.0, key.1));
                (ok, record) = (true, true);
            } else {
                if st.pending.take() != Some((grant, key.0.clone(), key.1.clone())) {
                    st.bad.push(format!("pair:{line}"));
                    return false;
                }
                ok = st.reject_delivered.as_ref() != Some(&key);
                if ok && key.1 == "SKILL.md" {
                    st.delivered.insert(key.0);
                }
                record = true;
            }
        }
        _ => st.bad.push(format!("op:{line}")),
    }
    if record {
        st.events.push(req);
    }
    ok
}

impl MockHost {
    fn start(
        key: String,
        dir: PathBuf,
        snap: String,
        count: usize,
        files: BTreeMap<(String, String), (PathBuf, Vec<u8>)>,
        sock_mode: u32,
    ) -> Self {
        let sock = dir.join("rpc");
        let listener = UnixListener::bind(&sock).unwrap();
        fs::set_permissions(&sock, fs::Permissions::from_mode(sock_mode)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let state = Arc::new(Mutex::new(HostState {
            grant: String::new(),
            snap,
            count,
            files,
            delivered: BTreeSet::new(),
            pending: None,
            reject_delivered: None,
            revoked: false,
            events: Vec::new(),
            bad: Vec::new(),
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let (st_bg, stop_bg) = (Arc::clone(&state), Arc::clone(&stop));
        let worker = thread::spawn(move || {
            while !stop_bg.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
                        let mut line = String::new();
                        let n = BufReader::new(&mut stream)
                            .take(8193)
                            .read_line(&mut line)
                            .unwrap_or(0);
                        if n > 0 && n <= 8192 && line.ends_with('\n') {
                            let reply = if handle_host_req(line.trim_end_matches('\n'), &st_bg) {
                                b"ok\n"
                            } else {
                                b"no\n"
                            };
                            let _ = stream.write_all(reply).and_then(|()| stream.flush());
                        }
                    }
                    Err(_) if stop_bg.load(Ordering::Acquire) => break,
                    Err(_) => thread::sleep(Duration::from_millis(5)),
                }
            }
        });
        Self {
            key,
            dir,
            state,
            stop,
            worker: Some(worker),
        }
    }
    fn events(&self) -> Vec<Value> {
        self.state.lock().unwrap().events.clone()
    }
    fn bad(&self) -> Vec<String> {
        self.state.lock().unwrap().bad.clone()
    }
}
impl Drop for MockHost {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
        let _ = fs::remove_file(self.dir.join("rpc"));
        let _ = fs::remove_dir(&self.dir);
    }
}

fn event_pos(events: &[Value], op: &str, name: &str, rel: &str) -> usize {
    events
        .iter()
        .position(|e| e["op"] == op && e["name"] == name && e["rel"] == rel)
        .unwrap_or_else(|| panic!("missing {op} {name}/{rel} in {events:?}"))
}

fn pin_single(
    ws: &TempWorkspace,
    name: &str,
    (dir_mode, sock_mode): (u32, u32),
    snap: &str,
    skill: &str,
    path: &Path,
    body: &[u8],
) -> (MockHost, PathBuf) {
    let (key, dir) = fresh_host_dir(Some(dir_mode));
    let files = BTreeMap::from([(
        (skill.to_owned(), "SKILL.md".to_owned()),
        (path.to_path_buf(), body.to_vec()),
    )]);
    let host = MockHost::start(key.clone(), dir, snap.to_owned(), 1, files, sock_mode);
    let manifest = v3_manifest(
        &key,
        snap,
        body.len(),
        json!([v3_skill(skill, "catalog", "1.0.0", path, body)]),
    );
    host.state.lock().unwrap().grant = sha256_hex(&manifest);
    let pin = ws.root.join(name);
    fs::write(&pin, &manifest).unwrap();
    (host, pin)
}

fn assert_blocked(ws: &TempWorkspace, pin: &Path, body_path: &Path, marker: &str) {
    let mut mcp = McpSession::spawn(ws, pin);
    let (mut saw_err, mut leaked) = (false, false);
    for (m, p) in [
        (
            "skills/list",
            json!({"_meta": {"io.modelcontextprotocol/protocolVersion": "2026-07-28"}}),
        ),
        ("skills/get", json!({"name": "blocked-skill"})),
        (
            "tools/call",
            json!({"name": "skills_get", "arguments": {"name": "blocked-skill"}}),
        ),
    ] {
        let Some(resp) = mcp.try_call(m, p) else {
            break;
        };
        assert!(
            resp["error"].is_object() && resp.get("result").is_none(),
            "{resp:?}"
        );
        leaked |= resp.to_string().contains(marker);
        saw_err = true;
    }
    let (status, stderr) = mcp.finish();
    assert!(
        (saw_err || !status.success()) && !leaked && !stderr.contains(marker),
        "{stderr}"
    );
    assert!(!body_path.exists());
}

#[test]
fn schema3_stdio_pagination_lazy_host_read_delivery_and_revoke() {
    let ws = TempWorkspace::new("af-schema3-e2e");
    let (key, dir) = fresh_host_dir(Some(0o700));
    let (snap, other_snap) = (
        sha256_hex(b"schema3-snapshot-21"),
        sha256_hex(b"schema3-snapshot-other"),
    );
    let (ref_body, ref_path) = (
        b"Private lazy reference",
        ws.root.join("skills/skill-00/example.md"),
    );
    let (mut files, mut skills) = (BTreeMap::new(), Vec::new());
    let (mut body_00, mut path_00, mut path_01, mut budget) = (
        String::new(),
        PathBuf::new(),
        PathBuf::new(),
        ref_body.len(),
    );
    for idx in 0..21usize {
        let name = format!("skill-{idx:02}");
        let (src, ver) = if idx == 1 {
            ("local", "2.1.0")
        } else {
            ("catalog", "1.0.0")
        };
        let body = format!("---\nname: {name}\ndescription: Skill {idx:02}\n---\nBody {name}");
        let path = ws.root.join("skills").join(&name).join("SKILL.md");
        files.insert(
            (name.clone(), "SKILL.md".to_owned()),
            (path.clone(), body.as_bytes().to_vec()),
        );
        let mut entry = v3_skill(&name, src, ver, &path, body.as_bytes());
        entry["description"] = json!(format!("Skill {idx:02}"));
        if idx == 0 {
            budget += body.len();
            body_00 = body;
            path_00 = path;
            files.insert(
                (name, "example.md".to_owned()),
                (ref_path.clone(), ref_body.to_vec()),
            );
            entry["files"] = json!([{"rel": "example.md", "path": ref_path, "sha256": sha256_hex(ref_body), "bytes": ref_body.len()}]);
        } else if idx == 1 {
            budget += body.len();
            path_01 = path;
        }
        skills.push(entry);
    }
    skills.swap(0, 20);
    let manifest = v3_manifest(&key, &snap, budget, Value::Array(skills));
    let (grant, pin) = (sha256_hex(&manifest), ws.root.join("catalog-v3.json"));
    fs::write(&pin, &manifest).unwrap();
    let host = MockHost::start(key, dir, snap.clone(), 21, files, 0o600);
    host.state.lock().unwrap().grant = grant.clone();
    assert!(!path_00.exists() && !ref_path.exists() && !path_01.exists());

    let mut mcp = McpSession::spawn(&ws, &pin);
    assert_eq!(
        mcp.call("initialize", json!({"protocolVersion": "2026-07-28"}))["result"]["protocolVersion"],
        "2026-07-28"
    );
    let next_cursor = format!("20:{snap}");
    let p1 = mcp.call("skills/list", json!({}));
    assert_eq!(
        (
            p1["result"]["ttlMs"].as_u64(),
            p1["result"]["snapshot_sha256"].as_str(),
            p1["result"]["nextCursor"].as_str()
        ),
        (Some(0), Some(snap.as_str()), Some(next_cursor.as_str()))
    );
    assert!(!p1.to_string().contains(ws.root.to_str().unwrap()));
    let items = p1["result"]["skills"].as_array().unwrap();
    assert_eq!(items.len(), 20);
    assert_eq!(
        (
            items[0]["uri"].as_str(),
            items[0]["frontmatter"]["name"].as_str(),
            items[0]["sha256"].as_str(),
            items[0]["bytes"].as_u64()
        ),
        (
            Some("skill://run/skill-00/SKILL.md"),
            Some("skill-00"),
            Some(sha256_hex(body_00.as_bytes()).as_str()),
            Some(body_00.len() as u64)
        )
    );
    assert_eq!(
        (
            items[1]["source"].as_str(),
            items[1]["version"].as_str(),
            items[19]["frontmatter"]["name"].as_str()
        ),
        (Some("local"), Some("2.1.0"), Some("skill-19"))
    );
    assert!(!path_00.exists() && !ref_path.exists());
    assert!(host.events().iter().any(|e| e["op"] == "list"
        && e["grant"] == grant
        && e["cursor"].is_null()
        && e["limit"] == 20));
    let p2 = mcp.call("skills/list", json!({"cursor": next_cursor}));
    assert_eq!(p2["result"]["skills"][0]["frontmatter"]["name"], "skill-20");
    assert!(p2["result"].get("nextCursor").is_none_or(Value::is_null));
    assert!(
        host.events()
            .iter()
            .any(|e| e["op"] == "list" && e["cursor"] == next_cursor && e["limit"] == 20)
    );

    let sc1 = mcp.call(
        "tools/call",
        json!({"name": "skills_list", "arguments": {}}),
    )["result"]["structuredContent"]
        .clone();
    assert_eq!(
        (
            sc1["snapshot_sha256"].as_str(),
            sc1["nextCursor"].as_str(),
            sc1["skills"].as_array().unwrap().len(),
            sc1["skills"][1]["source"].as_str(),
            sc1["skills"][1]["version"].as_str()
        ),
        (
            Some(snap.as_str()),
            Some(next_cursor.as_str()),
            20,
            Some("local"),
            Some("2.1.0")
        )
    );
    let sc2 = mcp.call(
        "tools/call",
        json!({"name": "skills_list", "arguments": {"cursor": next_cursor}}),
    )["result"]["structuredContent"]
        .clone();
    assert_eq!(sc2["skills"][0]["name"], "skill-20");
    assert!(sc2.get("nextCursor").is_none_or(Value::is_null));
    for bad in [
        format!(" 20:{snap}"),
        "   ".to_owned(),
        format!("20:{other_snap}"),
        "1".to_owned(),
    ] {
        let r = mcp.call("skills/list", json!({"cursor": bad}));
        assert!(
            r["error"].is_object() && r.get("result").is_none(),
            "{bad:?}: {r:?}"
        );
    }
    assert!(
        mcp.call(
            "tools/call",
            json!({"name": "skills_list", "arguments": {"cursor": format!("20:{other_snap}")}})
        )["error"]
            .is_object()
    );

    assert!(
        mcp.call(
            "resources/read",
            json!({"uri": "skill://run/skill-00/example.md"})
        )["error"]
            .is_object()
            && !ref_path.exists()
    );
    let meta_00 = mcp.call(
        "skills/get",
        json!({
            "name": "skill-00",
            "_meta": {"io.modelcontextprotocol/protocolVersion": "2025-11-25"}
        }),
    );
    assert_eq!(
        (
            meta_00["result"]["skill"]["frontmatter"]["description"].as_str(),
            meta_00["result"]["skill"]["source"].as_str(),
            meta_00["result"]["skill"]["version"].as_str(),
            meta_00["result"]["snapshot_sha256"].as_str(),
            meta_00["result"]["ttlMs"].as_u64()
        ),
        (
            Some("Skill 00"),
            Some("catalog"),
            Some("1.0.0"),
            Some(snap.as_str()),
            Some(0)
        )
    );
    assert!(
        meta_00["result"].get("resultType").is_none()
            && meta_00["result"].get("cacheScope").is_none()
    );
    assert!(!path_00.exists());
    let got_00 = mcp.call(
        "tools/call",
        json!({"name": "skills_get", "arguments": {"name": "skill-00"}}),
    );
    assert_eq!(
        (
            got_00["result"]["content"][0]["text"].as_str(),
            got_00["result"]["structuredContent"]["source"].as_str(),
            got_00["result"]["structuredContent"]["version"].as_str(),
            got_00["result"]["structuredContent"]["snapshot_sha256"].as_str()
        ),
        (
            Some(body_00.as_str()),
            Some("catalog"),
            Some("1.0.0"),
            Some(snap.as_str())
        )
    );
    assert!(path_00.exists() && !ref_path.exists());
    assert_eq!(
        mcp.call(
            "resources/read",
            json!({"uri": "skill://run/skill-00/example.md"})
        )["result"]["contents"][0]["text"],
        std::str::from_utf8(ref_body).unwrap()
    );
    assert!(ref_path.exists() && !path_01.exists());
    let ev = host.events();
    let (rb, db, rr, dr) = (
        event_pos(&ev, "read", "skill-00", "SKILL.md"),
        event_pos(&ev, "delivered", "skill-00", "SKILL.md"),
        event_pos(&ev, "read", "skill-00", "example.md"),
        event_pos(&ev, "delivered", "skill-00", "example.md"),
    );
    assert!(rb < db && db < rr && rr < dr);

    let res_start = ev.len();
    let r1 = mcp.call("resources/list", json!({}));
    assert_eq!(
        (
            r1["result"]["ttlMs"].as_u64(),
            r1["result"]["snapshot_sha256"].as_str(),
            r1["result"]["nextCursor"].as_str(),
            r1["result"]["resources"].as_array().unwrap().len()
        ),
        (Some(0), Some(snap.as_str()), Some(next_cursor.as_str()), 21)
    );
    assert!(
        host.events()[res_start..]
            .iter()
            .any(|e| e["op"] == "list" && e["grant"] == grant && e["cursor"].is_null())
    );
    let r2 = mcp.call("resources/list", json!({"cursor": next_cursor}));
    assert_eq!(r2["result"]["resources"].as_array().unwrap().len(), 1);
    assert!(r2["result"].get("nextCursor").is_none_or(Value::is_null));

    host.state.lock().unwrap().revoked = true;
    for (m, p) in [
        ("skills/list", json!({})),
        ("skills/get", json!({"name": "skill-01"})),
        ("resources/list", json!({})),
        (
            "tools/call",
            json!({"name": "skills_get", "arguments": {"name": "skill-01"}}),
        ),
        (
            "resources/read",
            json!({"uri": "skill://run/skill-01/SKILL.md"}),
        ),
    ] {
        let resp = mcp.call(m, p);
        let raw = resp.to_string();
        assert!(
            resp["error"].is_object()
                && resp.get("result").is_none()
                && !raw.contains("skill-01")
                && !raw.contains("Skill 01")
                && !raw.contains("local")
                && !raw.contains("2.1.0")
                && !raw.contains(&snap),
            "{m}: {resp:?}"
        );
    }
    fs::remove_file(&pin).unwrap();
    assert!(mcp.call("initialize", json!({}))["error"].is_object() && !path_01.exists());
    assert!(
        host.events()
            .iter()
            .all(|e| !(e["op"] == "read" && e["name"] == "skill-01"))
            && host.bad().is_empty()
    );
    assert!(mcp.finish().0.success());
}

#[test]
fn schema3_rejects_invalid_meta_delivery_denial_and_arbitrary_sockets() {
    let ws = TempWorkspace::new("af-schema3-neg");
    let (zero_key, zero_snap, probe_pin) =
        ("0".repeat(32), "0".repeat(64), ws.root.join("probe.json"));
    fs::write(&probe_pin, v3_manifest(&zero_key, &zero_snap, 0, json!([]))).unwrap();
    let mut probe_mcp = McpSession::spawn(&ws, &probe_pin);
    let probe = probe_mcp.call(
        "skills/list",
        json!({"_meta": {"io.modelcontextprotocol/protocolVersion": "2026-07-28"}}),
    );
    assert_eq!(
        (
            probe["result"]["skills"].clone(),
            probe["result"]["ttlMs"].as_u64(),
            probe["result"]["snapshot_sha256"].as_str()
        ),
        (json!([]), Some(0), Some(zero_snap.as_str()))
    );
    for (m, p) in [
        (
            "tools/call",
            json!({"name": "skills_list", "arguments": {}}),
        ),
        ("resources/list", json!({})),
        ("skills/get", json!({"name": "skill-01"})),
    ] {
        let resp = probe_mcp.call(m, p);
        assert!(
            resp["error"].is_object() && resp.get("result").is_none(),
            "{m}: {resp:?}"
        );
    }
    assert!(probe_mcp.finish().0.success());

    let (valid_key, valid_snap, sample_path, sample_body) = (
        "1".repeat(32),
        sha256_hex(b"valid-snap"),
        ws.root.join("sample/SKILL.md"),
        b"---\nname: alpha\ndescription: Alpha\n---\nSample",
    );
    let base = || v3_skill("alpha", "catalog", "1.0.0", &sample_path, sample_body);
    let mut bad: Vec<Vec<u8>> = [
        zero_key,
        "../evil".to_owned(),
        "A".repeat(32),
        "a".repeat(31),
    ]
    .into_iter()
    .map(|k| v3_manifest(&k, &valid_snap, sample_body.len(), json!([base()])))
    .collect();
    for (field, val) in [
        ("source", None),
        ("source", Some("")),
        ("version", None),
        ("version", Some("")),
    ] {
        let mut s = base();
        match val {
            Some(v) => {
                s[field] = json!(v);
            }
            None => {
                s.as_object_mut().unwrap().remove(field);
            }
        }
        bad.push(v3_manifest(
            &valid_key,
            &valid_snap,
            sample_body.len(),
            json!([s]),
        ));
    }
    let mut dup = base();
    dup["source"] = json!("other");
    bad.push(v3_manifest(
        &valid_key,
        &valid_snap,
        sample_body.len(),
        json!([base(), dup]),
    ));
    for addr in ["socket", "socket_path", "rpc"] {
        let mut m: Value = serde_json::from_slice(&v3_manifest(
            &valid_key,
            &valid_snap,
            sample_body.len(),
            json!([base()]),
        ))
        .unwrap();
        m[addr] = json!("/tmp/evil.sock");
        bad.push(serde_json::to_vec(&m).unwrap());
    }
    for (idx, raw) in bad.iter().enumerate() {
        let p = ws.root.join(format!("bad-v3-{idx}.json"));
        fs::write(&p, raw).unwrap();
        let out = ws.run_af(
            &ws.root,
            &["skill", "mcp", "--pin-manifest", p.to_str().unwrap()],
            Some(""),
            &[],
        );
        assert!(
            out.status.code() == Some(2) && out.stdout.is_empty(),
            "{idx}: {out:?}"
        );
    }
    let flag_out = ws.run_af(
        &ws.root,
        &[
            "skill",
            "mcp",
            "--socket",
            "/tmp/evil.sock",
            "--pin-manifest",
            probe_pin.to_str().unwrap(),
        ],
        Some(""),
        &[],
    );
    assert!(
        flag_out.status.code() == Some(2) && flag_out.stdout.is_empty(),
        "{flag_out:?}"
    );

    let (blocked_marker, blocked_path) =
        ("BLOCKED_SOCKET_NO_LEAK", ws.root.join("blocked/SKILL.md"));
    let blocked_body =
        format!("---\nname: blocked-skill\ndescription: Blocked\n---\n{blocked_marker}");
    let (real_host, _) = pin_single(
        &ws,
        "real-v3.json",
        (0o700, 0o600),
        &valid_snap,
        "blocked-skill",
        &blocked_path,
        blocked_body.as_bytes(),
    );
    let (link_key, link_dir) = fresh_host_dir(None);
    symlink(&real_host.dir, &link_dir).unwrap();
    let _rm_link = RmFile(link_dir);
    let link_manifest = v3_manifest(
        &link_key,
        &valid_snap,
        blocked_body.len(),
        json!([v3_skill(
            "blocked-skill",
            "catalog",
            "1.0.0",
            &blocked_path,
            blocked_body.as_bytes()
        )]),
    );
    real_host.state.lock().unwrap().grant = sha256_hex(&link_manifest);
    let link_pin = ws.root.join("link-v3.json");
    fs::write(&link_pin, &link_manifest).unwrap();
    assert_blocked(&ws, &link_pin, &blocked_path, blocked_marker);
    assert!(real_host.events().is_empty());
    for (dm, sm) in [(0o755, 0o600), (0o700, 0o644)] {
        let (h, p) = pin_single(
            &ws,
            &format!("perm-{dm:o}-{sm:o}.json"),
            (dm, sm),
            &valid_snap,
            "blocked-skill",
            &blocked_path,
            blocked_body.as_bytes(),
        );
        assert_blocked(&ws, &p, &blocked_path, blocked_marker);
        assert!(h.events().is_empty());
    }

    let (denied_marker, denied_path) = ("DELIVERY_DENIED_NO_LEAK", ws.root.join("denied/SKILL.md"));
    let denied_body = format!("---\nname: denied-skill\ndescription: Denied\n---\n{denied_marker}");
    let (denied_host, denied_pin) = pin_single(
        &ws,
        "denied-v3.json",
        (0o700, 0o600),
        &valid_snap,
        "denied-skill",
        &denied_path,
        denied_body.as_bytes(),
    );
    denied_host.state.lock().unwrap().reject_delivered =
        Some(("denied-skill".to_owned(), "SKILL.md".to_owned()));
    let mut denied_mcp = McpSession::spawn(&ws, &denied_pin);
    let resp = denied_mcp.call(
        "tools/call",
        json!({"name": "skills_get", "arguments": {"name": "denied-skill"}}),
    );
    assert!(
        resp["error"].is_object()
            && resp.get("result").is_none()
            && !resp.to_string().contains(denied_marker)
            && !resp.to_string().contains(&denied_host.key),
        "{resp:?}"
    );
    let ev = denied_host.events();
    assert!(
        event_pos(&ev, "read", "denied-skill", "SKILL.md")
            < event_pos(&ev, "delivered", "denied-skill", "SKILL.md")
            && denied_host.bad().is_empty()
    );
    let (_, stderr) = denied_mcp.finish();
    assert!(
        !stderr.contains(denied_marker) && !stderr.contains(&denied_host.key),
        "{stderr}"
    );
}
