#![forbid(unsafe_code)]

#[path = "common/codemode.rs"]
mod codemode;
#[path = "support/prebuilt_bin.rs"]
mod prebuilt_bin;

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};

use af_desk_server::git_env::command_std_without_git_env;
use af_desk_server::mcp_contract::{
    validate_codemode_tool_descriptor, validate_dual_payload_tool_call_result,
};
use af_journey_runner::sandbox::SANDBOX_TOKEN;
use codemode::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const LEASE: &str = "lease-1";
const COMMIT: &str = "ab1234567890abcdef1234567890abcdef123456";

fn provider_command(provider: &str, record: &Value) -> Option<Value> {
    match provider {
        "claude" => record["mcpConfigs"].as_array()?.iter().find_map(|c| {
            serde_json::from_str::<Value>(c["content"].as_str()?).unwrap()["mcpServers"]
                .get("afdesk_qa")
                .cloned()
        }),
        "codex" => {
            let mut config = json!({});
            for arg in record["argv"].as_array()? {
                if let Some(setting) = arg.as_str()?.strip_prefix("mcp_servers.afdesk_qa.") {
                    let (key, value) = setting.split_once('=').unwrap();
                    let parsed: Value = serde_json::from_str(value).unwrap();
                    if let Some(var) = key.strip_prefix("env.") {
                        config["env"][var] = parsed;
                    } else {
                        config[key] = parsed;
                    }
                }
            }
            config.get("command")?;
            Some(config)
        }
        "agy" | "grok" => record["stdin"].as_array()?.iter().find_map(|line| {
            let message: Value = serde_json::from_str(line.as_str()?).unwrap();
            message
                .pointer("/params/mcpServers")?
                .as_array()?
                .iter()
                .find(|s| s["name"] == "afdesk_qa")
                .cloned()
        }),
        _ => panic!("unknown provider"),
    }
}

struct Client {
    child: Child,
    output: BufReader<ChildStdout>,
    tools: Vec<Value>,
    id: u32,
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Client {
    fn new(config: &Value) -> Self {
        let mut command = command_std_without_git_env(config["command"].as_str().unwrap());
        command
            .env_remove("AFDESK_QA_SERVER_URL")
            .env_remove("AFDESK_QA_SESSION_ID")
            .env_remove("AFDESK_QA_SURFACE_TOKEN");
        if let Some(env) = config["env"].as_object() {
            for (key, value) in env {
                command.env(key, value.as_str().unwrap());
            }
        } else if let Some(env) = config["env"].as_array() {
            for var in env {
                command.env(
                    var["name"].as_str().unwrap(),
                    var["value"].as_str().unwrap(),
                );
            }
        }
        let mut child = command
            .args(
                config["args"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|a| a.as_str().unwrap()),
            )
            .env_remove("AFDESK_B_OFF")
            .env_remove("AF_B_OFF")
            .env_remove("AFDESK_QA_MCP_OFF")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let output = BufReader::new(child.stdout.take().unwrap());
        let mut client = Self {
            child,
            output,
            tools: Vec::new(),
            id: 0,
        };
        for (version, expected) in [
            ("2025-06-18", "2025-06-18"),
            ("2025-11-25", "2025-11-25"),
            ("2025-03-26", "2025-11-25"),
        ] {
            let init = client.rpc("initialize",json!({"protocolVersion":version,"capabilities":{},"clientInfo":{"name":"qa-e2e","version":"1"}}));
            assert_eq!(init["protocolVersion"], expected);
            assert_eq!(init["serverInfo"]["name"], "afdesk_qa");
        }
        client.tools = client.rpc("tools/list", json!({}))["tools"]
            .as_array()
            .unwrap()
            .clone();
        assert_eq!(client.tools.len(), 7);
        for t in &client.tools {
            validate_codemode_tool_descriptor(t, t["name"].as_str().unwrap()).unwrap();
            let name = t["name"].as_str().unwrap();
            let read = matches!(name, "qa_snapshot" | "qa_logs");
            assert_eq!(
                t["annotations"],
                json!({"readOnlyHint":read,"destructiveHint":matches!(name,"qa_act"|"qa_replay"),"idempotentHint":read,"openWorldHint":false})
            );
        }
        client
    }

    fn rpc(&mut self, method: &str, params: Value) -> Value {
        self.id += 1;
        let request = json!({"jsonrpc":"2.0","id":self.id,"method":method,"params":params});
        writeln!(self.child.stdin.as_mut().unwrap(), "{request}").unwrap();
        let mut line = String::new();
        assert!(self.output.read_line(&mut line).unwrap() > 0);
        let response: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(response["id"], self.id);
        response.get("result").expect("JSON-RPC result").clone()
    }

    fn call(&mut self, name: &str, args: Value, error: bool) -> Value {
        let result = self.rpc("tools/call", json!({"name":name,"arguments":args}));
        let descriptor = self.tools.iter().find(|t| t["name"] == name).unwrap();
        validate_dual_payload_tool_call_result(&result, &descriptor["outputSchema"], name).unwrap();
        assert_eq!(result["isError"], error, "{result}");
        result["structuredContent"]["data"].clone()
    }
}

fn nodes(secret: &str) -> Vec<Value> {
    let mut nodes = vec![
        json!({"surface":"web","kind":"checkbox","testId":"enabled","checked":false}),
        json!({"surface":"web","kind":"textbox","secure":true,"value":"private-field-value"}),
        json!({"surface":"web","kind":"status","label":secret}),
    ];
    nodes.push(json!({"surface":"web","kind":"K".repeat(60),"testId":"T".repeat(60),"label":"\"".repeat(60),"bounds":[100,200,300,400],"selected":true}));
    nodes.push(json!({"surface":"web","kind":"textbox","secure":true,"value":"1"}));
    nodes.extend((0..60).map(|i| json!({"surface":"web","kind":"button","testId":format!("row-{i}"),"label":"가".repeat(260)})));
    nodes.extend((0..50).map(|i| json!({"surface":"web","kind":"link","container":i.to_string(),"testId":format!("link-{i}")})));
    nodes
}

fn exercise(client: &mut Client) -> Value {
    let secret = ["gh", "p_", &"a".repeat(40)].concat();
    let nodes = nodes(&secret);
    let input = json!({"lease_id":LEASE,"commit_sha":COMMIT,"nodes":nodes,"logs":format!("ready\n{secret}\nprivate-field-value")});
    let start = client.call("qa_record_start", input, false);
    let snap = client.call("qa_snapshot", json!({}), false);
    assert_eq!(start, snap);
    let text = snap["snapshot"].as_str().unwrap();
    assert!(
        text.contains("@e1 [checkbox]") && text.contains("folded") && text.contains("REDACTED")
    );
    assert_eq!(text.lines().count(), 30);
    assert_eq!(
        text.lines().map(|line| line.chars().count()).max(),
        Some(250)
    );
    assert!(!text.contains(&secret) && !text.contains("private-field-value"));
    assert!(snap["foldedCount"].as_u64().unwrap() > 0);
    client.call("qa_act", json!({"reference":"@e9999","action":"tap"}), true);
    client.call("qa_act", json!({"reference":"@e1","action":"tap"}), false);
    client.call("qa_assert", json!({"reference":"@e1"}), false);
    let stopped = client.call("qa_record_stop", json!({}), false);
    let bundle = stopped["bundle_json"].as_str().unwrap();
    assert!(!bundle.contains(&secret) && !bundle.contains("private-field-value"));
    assert_eq!(
        stopped["cache_sha256"],
        format!("{:x}", Sha256::digest(bundle.as_bytes()))
    );
    let evidence: Value = serde_json::from_str(bundle).unwrap();
    assert_eq!(evidence["lease_id"], LEASE);
    assert_eq!(evidence["commit_sha"], COMMIT);
    assert_eq!(evidence["nodes"][2]["kind"], "status");
    assert_eq!(evidence["nodes"][4]["value"], "[REDACTED]");
    assert_eq!(evidence["nodes"][6]["testId"], "row-1");
    assert_eq!(evidence["nodes"][66]["testId"], "link-1");
    assert_eq!(evidence["nodes"][66]["container"], "1");
    assert_eq!(evidence["logs"][0], "ready");
    assert_eq!(evidence["logs"].as_array().unwrap().len(), 3);
    assert!(
        evidence["logs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l.as_str().unwrap().contains("REDACTED"))
    );
    let hash = |value: Value| format!("{:x}", Sha256::digest(value.to_string().as_bytes()));
    let mut previous = hash(json!([
        "afdesk.qa.v1",
        LEASE,
        COMMIT,
        evidence["nodes"],
        evidence["logs"]
    ]));
    for entry in evidence["entries"].as_array().unwrap() {
        previous = hash(json!([previous, entry["operation"]]));
        assert_eq!(entry["sha256"], previous);
    }
    let args = json!({"lease_id":LEASE,"commit_sha":COMMIT,"bundle_json":bundle,"cache_sha256":stopped["cache_sha256"]});
    client.call("qa_replay", args.clone(), true);
    for (key, value) in [
        ("lease_id", ""),
        ("commit_sha", "bogus"),
        ("cache_sha256", &"A".repeat(64)),
    ] {
        let mut invalid = args.clone();
        invalid[key] = json!(value);
        let reply = client.rpc(
            "tools/call",
            json!({"name":"qa_replay","arguments":invalid}),
        );
        assert!(
            reply.to_string().contains(&format!("invalid {key}")),
            "{reply}"
        );
    }
    let mut corrupt = evidence;
    corrupt["entries"][0]["sha256"] = json!("0".repeat(64));
    let mut forged = args.clone();
    let bytes = corrupt.to_string();
    forged["cache_sha256"] = json!(format!("{:x}", Sha256::digest(bytes.as_bytes())));
    forged["bundle_json"] = json!(bytes);
    let error = client.rpc("tools/call", json!({"name":"qa_replay","arguments":forged}));
    assert!(error.to_string().contains("evidence chain mismatch"));
    let mut wrong = args;
    wrong["lease_id"] = json!("other-lease");
    let error = client.rpc("tools/call", json!({"name":"qa_replay","arguments":wrong}));
    assert!(error.to_string().contains("evidence binding mismatch"));
    stopped
}

fn runner() -> PathBuf {
    if let Some(prebuilt) = prebuilt_bin::from_env("AFDESK_JOURNEY_RUNNER_BIN") {
        return prebuilt;
    }
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.toml");
    let build = Command::new(env!("CARGO"))
        .args([
            "build",
            "--locked",
            "--message-format=json",
            "--manifest-path",
        ])
        .arg(manifest)
        .args(["-p", "af-journey-runner", "--bin", "af-journey-runner"])
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    String::from_utf8(build.stdout)
        .unwrap()
        .lines()
        .filter_map(|line| {
            let message: Value = serde_json::from_str(line).ok()?;
            (message["target"]["name"] == "af-journey-runner")
                .then(|| message["executable"].as_str().map(PathBuf::from))
                .flatten()
        })
        .next()
        .expect("Cargo runner executable")
}

fn write_executable(path: &Path, body: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    fs::write(path, body).expect("write executable");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod executable");
}

async fn navigate(server: &ChildServer, session: &str, url: &str) {
    let (status, _) = http_req_with_bearer(
        server.port,
        http::Method::POST,
        &format!("/api/qa/browser/sessions/{session}/navigate"),
        SANDBOX_TOKEN,
        Some(json!({"url":url})),
    )
    .await
    .unwrap();
    assert!(status.is_success());
}

async fn strict_proofs(
    root: &Path,
    stopped: &Value,
    server: ChildServer,
    session: &str,
    app: ChildServer,
) {
    let base = format!("http://127.0.0.1:{}", server.port);
    let runner = runner();
    let cache = root.join(".e2e/cache");
    fs::create_dir_all(&cache).unwrap();
    let key = &stopped["cache_sha256"];
    let file = cache.join(format!("{}.json", key.as_str().unwrap()));
    let bytes = stopped["bundle_json"].as_str().unwrap();
    fs::write(&file, bytes).unwrap();
    let ui = json!({"cache_sha256":key,"lease_id":LEASE,"commit_sha":COMMIT});
    let mut journey = json!({"schemaVersion":1,"id":"Q1","title":"Settings","category":"smoke","ciBucket":"ci1","tiers":["T0_fake"],"steps":[{"id":"toggle","actor":"user","tier":"T0","intent":"Toggle setting","ui":ui}]});
    let path = root.join("toggle.journey.json");
    let trap_dir = root.join("provider-bin");
    for provider in ["claude", "codex", "agy", "af"] {
        write_executable(
            &trap_dir.join(provider),
            "#!/bin/sh\nprintf called >> provider-invocations\nexit 99\n",
        );
    }
    let run = |flag: &str, spec: &Value, error: Option<&str>| {
        fs::write(&path, spec.to_string()).unwrap();
        let output = Command::new(&runner)
            .current_dir(root)
            .env_clear()
            .env("AFDESK_QA_SERVER_URL", &base)
            .env("AFDESK_QA_SESSION_ID", session)
            .env("AFDESK_QA_SURFACE_TOKEN", SANDBOX_TOKEN)
            .env("HOME", root)
            .env("PATH", &trap_dir)
            .env("AFDESK_B_OFF", "1")
            .args(["run", flag, "--only"])
            .arg(&path)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.success(), error.is_none(), "{stderr}");
        if let Some(expected) = error {
            assert!(stderr.contains(expected), "{stderr}");
            if matches!(expected, "UI_SURFACE_UNREACHABLE" | "UI_CACHE_MISS") {
                assert_eq!(output.status.code(), Some(2));
            }
        } else {
            assert_eq!(
                serde_json::from_slice::<Value>(&output.stdout).unwrap()["operations"],
                2
            );
        }
    };
    let url = format!("http://127.0.0.1:{}/?token={TEST_TOKEN}", app.port);
    for flag in ["--strict-cache", "--strict-replay"] {
        navigate(&server, session, &url).await;
        run(flag, &journey, None);
        fs::remove_file(&file).unwrap();
        run(flag, &journey, Some("UI_CACHE_MISS"));
        fs::write(&file, bytes).unwrap();
    }
    let mut t0 = journey.clone();
    t0["steps"][0]["ui"]["session_id"] = json!("$VAR_BROWSER");
    t0["steps"].as_array_mut().unwrap().insert(0,json!({"id":"open","tier":"T0","actor":"user","intent":"Open browser","api":{"method":"POST","path":"/api/qa/browser/sessions","body":{"url":url},"expectStatus":201},"save":{"browser":"/session/sessionId"}}));
    t0["steps"].as_array_mut().unwrap().push(json!({"id":"close","tier":"T0","actor":"user","intent":"Close browser","api":{"method":"DELETE","path":"/api/qa/browser/sessions/$VAR_BROWSER","expectStatus":200}}));
    fs::write(&path, t0.to_string()).unwrap();
    let t0_run = Command::new(&runner)
        .args(["run", "--only"])
        .arg(&path)
        .arg("--server-bin")
        .arg(env!("CARGO_BIN_EXE_af-desk-server"))
        .arg("--migrations-dir")
        .arg(migrations_dir())
        .output()
        .unwrap();
    assert!(
        t0_run.status.success(),
        "{}",
        String::from_utf8_lossy(&t0_run.stderr)
    );

    fs::write(root.join("web/index.html"), r#"<input data-testid="query" aria-label="Search"><input data-testid="query" aria-label="Search">"#).unwrap();
    navigate(&server, session, &url).await;
    run("--strict-replay", &journey, Some("TargetAmbiguous"));
    let resource = root.join("web/page.txt");
    fs::write(&resource, "ready").unwrap();
    navigate(
        &server,
        session,
        &format!("http://127.0.0.1:{}/page.txt?token={TEST_TOKEN}", app.port),
    )
    .await;
    fs::remove_file(resource).unwrap();
    let (status, error) = http_req_with_bearer(
        server.port,
        http::Method::GET,
        &format!("/api/qa/browser/sessions/{session}/surface"),
        SANDBOX_TOKEN,
        None,
    )
    .await
    .unwrap();
    assert_eq!(status, http::StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(error["error"]["code"], "qa_page_status");
    run(
        "--strict-replay",
        &journey,
        Some("live page rejected observation"),
    );
    drop(app);
    run("--strict-replay", &journey, Some("UI_SURFACE_UNREACHABLE"));
    let (status, _) = http_req_with_bearer(
        server.port,
        http::Method::DELETE,
        &format!("/api/qa/browser/sessions/{session}"),
        SANDBOX_TOKEN,
        None,
    )
    .await
    .unwrap();
    assert!(status.is_success());
    run("--strict-replay", &journey, Some("UI_SURFACE_UNREACHABLE"));
    drop(server);
    run("--strict-cache", &journey, Some("UI_SURFACE_UNREACHABLE"));
    journey["steps"][0]["api"] = json!({"method":"GET","path":"/api/health","expectStatus":200});
    run(
        "--strict-cache",
        &journey,
        Some("strict replay requires UI-only T0 steps"),
    );
    journey["steps"][0]["ui"] = json!({"cacheSha256":key,"lease_id":LEASE,"commit_sha":COMMIT});
    run(
        "--strict-cache",
        &journey,
        Some("invalid strict UI journey"),
    );
    assert!(!root.join("provider-invocations").exists());
}

#[tokio::test]
async fn gate_five_provider_contract_evidence_replay_and_deletion() {
    let root = unique_temp_dir("qa-gate-five");
    let mut baseline = None;
    for provider in ["claude", "codex", "agy", "grok"] {
        for (off, qa_off) in [(false, false), (true, false), (false, true)] {
            if qa_off && provider != "grok" {
                continue;
            }
            let dir = root.join(format!("{provider}-{off}-{qa_off}"));
            fs::create_dir(&dir).unwrap();
            let (fake, record) = write_recording_fake_provider(&dir, provider, false);
            let server = spawn_server_subprocess(
                &dir,
                Some(&fake),
                &[
                    ("AFDESK_B_OFF", off.then_some("1")),
                    ("AFDESK_QA_MCP_OFF", qa_off.then_some("1")),
                ],
            )
            .await;
            assert!(server.data_dir.is_dir());
            send_provider_task(&dir, &server, provider, "Inspect the QA recording").await;
            let captured = wait_for_record_file(&record).await;
            let config = provider_command(provider, &captured);
            let expect_absent = off || qa_off;
            assert_eq!(
                config.is_none(),
                expect_absent,
                "{provider} off={off} qa_off={qa_off}"
            );
            if let Some(config) = config {
                assert_eq!(
                    fs::canonicalize(config["command"].as_str().unwrap()).unwrap(),
                    fs::canonicalize(env!("CARGO_BIN_EXE_af-desk-server")).unwrap()
                );
                assert_eq!(config["args"], json!(["qa-mcp"]));
                let mut client = Client::new(&config);
                let stopped = exercise(&mut client);
                let result = (client.tools.clone(), stopped);
                if let Some(b) = &baseline {
                    assert_eq!(&result, b);
                } else {
                    baseline = Some(result);
                }
            }
        }
    }

    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn live_dom_replay_device_off_must_fail() {
    let root = unique_temp_dir("live-dom");
    let web = root.join("web");
    fs::create_dir(&web).unwrap();
    fs::write(
        web.join("index.html"),
        r#"<input data-testid="query" aria-label="Search">"#,
    )
    .unwrap();
    let app =
        spawn_server_subprocess(&root.join("app"), None, &[("AFDESK_WEB_DIR", web.to_str())]).await;
    let server = spawn_server_with_token(&root.join("browser"), None, &[], SANDBOX_TOKEN).await;
    let base = format!("http://127.0.0.1:{}", server.port);
    let url = format!("http://127.0.0.1:{}/?token={TEST_TOKEN}", app.port);
    let (status, created) = http_req_with_bearer(
        server.port,
        http::Method::POST,
        "/api/qa/browser/sessions",
        SANDBOX_TOKEN,
        Some(json!({"url":url})),
    )
    .await
    .unwrap();
    assert_eq!(status, http::StatusCode::CREATED, "{created}");
    let session = created["session"]["sessionId"].as_str().unwrap();
    let mut recording = None;
    for provider in ["claude"] {
        let dir = root.join(provider);
        fs::create_dir(&dir).unwrap();
        let (fake, record) = write_recording_fake_provider(&dir, provider, false);
        let host = spawn_server_subprocess(
            &dir,
            Some(&fake),
            &[
                ("AFDESK_QA_SERVER_URL", Some(&base)),
                ("AFDESK_QA_SESSION_ID", None),
            ],
        )
        .await;
        send_provider_task(&dir, &host, provider, "Record the live QA session").await;
        let config = provider_command(provider, &wait_for_record_file(&record).await).unwrap();
        let mut client = Client::new(&config);
        navigate(&server, session, &url).await;
        let snap = client.call(
            "qa_record_start",
            json!({"lease_id":LEASE,"commit_sha":COMMIT,"session_id":session}),
            false,
        );
        assert!(
            snap["snapshot"].as_str().unwrap().contains("#query"),
            "{snap}"
        );
        client.call(
            "qa_act",
            json!({"reference":"@e1","action":"fill","value":"live result"}),
            false,
        );
        client.call("qa_assert", json!({"reference":"@e1"}), false);
        let stopped = client.call("qa_record_stop", json!({}), false);
        let observed = http_req_with_bearer(
            server.port,
            http::Method::GET,
            &format!("/api/qa/browser/sessions/{session}/surface"),
            SANDBOX_TOKEN,
            None,
        )
        .await
        .unwrap()
        .1;
        assert_eq!(observed["nodes"][0]["value"], "live result");
        let args = json!({"session_id":session,"cache_sha256":stopped["cache_sha256"],"lease_id":LEASE,"commit_sha":COMMIT,"bundle_json":stopped["bundle_json"]});
        let mismatch = client.rpc("tools/call", json!({"name":"qa_replay","arguments":args}));
        assert!(mismatch.to_string().contains("UI_START_STATE_MISMATCH"));
        navigate(&server, session, &url).await;
        assert_eq!(client.call("qa_replay", args, false)["operations"], 2);
        recording = Some(stopped);
    }
    let stopped = recording.unwrap();
    strict_proofs(&root, &stopped, server, session, app).await;
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn recording_recovers_after_empty_stop_and_expands_folded_rows() {
    let mut client =
        Client::new(&json!({"command":env!("CARGO_BIN_EXE_af-desk-server"),"args":["qa-mcp"]}));
    let mut rows:Vec<_> = (0..24).map(|i| json!({"surface":"web","kind":"button","testId":format!("item-{i}"),"label":format!("Item {i}")})).collect();
    rows.push(json!({"surface":"web","kind":"textbox","secure":true,"value":"1"}));
    let args =
        json!({"nodes":rows,"lease_id":LEASE,"commit_sha":COMMIT,"logs":"10:01 ready\n11:01 done"});
    client.call("qa_record_start", args.clone(), false);
    client.call("qa_record_stop", json!({}), true);
    let start = client.call("qa_record_start", args.clone(), false);
    assert!(!start["snapshot"].as_str().unwrap().contains("@e11 "));
    let page = client.call("qa_snapshot", json!({"offset":10}), false);
    assert!(page["snapshot"].as_str().unwrap().contains("Item 10"));
    client.call("qa_act", json!({"reference":"@e11","action":"tap"}), false);
    let logs = client.call(
        "qa_logs",
        json!({"since":0,"filter":"01","max_lines":1}),
        false,
    );
    assert_eq!(logs["lines"][0]["text"], "10:01 ready");
    assert_eq!(logs["more"], true);
    let next = client.call(
        "qa_logs",
        json!({"since":logs["cursor"],"max_lines":1}),
        false,
    );
    assert_eq!(next["lines"][0]["text"], "11:01 done");
    client.call("qa_record_stop", json!({}), false);
    let mut mapped = args;
    mapped["repo_root"] = json!(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."));
    mapped["nodes"][0]["testId"] = json!("app-sidebar");
    client.call("qa_record_start", mapped, false);
    client.call("qa_assert", json!({"reference":"@e1"}), false);
    client.call("qa_assert", json!({"reference":"@e2"}), true);
}

#[test]
fn composite_secure_value_is_absent_from_snapshot_logs_and_evidence() {
    let mut client = Client::new(&json!({
        "command":env!("CARGO_BIN_EXE_af-desk-server"), "args":["qa-mcp"]
    }));
    let prefix = "wrap-prefix:";
    let suffix = ":wrap-suffix";
    let token = ["gh", "p_", &"q".repeat(40)].concat();
    let composite = format!("{prefix}{token}{suffix}");
    let nodes = json!([
        {"surface":"web","kind":"status","label":composite},
        {"surface":"web","kind":"textbox","secure":true,"value":token},
        {"surface":"web","kind":"textbox","secure":true,"value":composite}
    ]);
    let builtin = ["gh", "p_", &"z".repeat(40)].concat();
    let logs = format!(
        "ready\r\nbefore {composite} after\nstandalone {builtin}\n{composite} -----BEGIN PRIVATE KEY-----\nkey-body-canary\n-----END PRIVATE KEY-----\nfinished"
    );
    client.call(
        "qa_record_start",
        json!({
            "lease_id":LEASE, "commit_sha":COMMIT, "nodes":nodes, "logs":logs
        }),
        false,
    );
    let snapshot = client.call("qa_snapshot", json!({}), false);
    client.call("qa_assert", json!({"reference":"@e1"}), false);
    let stopped = client.call("qa_record_stop", json!({}), false);
    let bundle = stopped["bundle_json"].as_str().unwrap();
    let evidence: Value = serde_json::from_str(bundle).unwrap();
    let snapshot = snapshot["snapshot"].as_str().unwrap();
    assert!(snapshot.contains("[REDACTED]"));
    assert_eq!(evidence["nodes"][0]["label"], "[REDACTED]");
    assert_eq!(evidence["logs"][0], "ready");
    assert_eq!(evidence["logs"][1], "[REDACTED]");
    assert!(
        evidence["logs"][2]
            .as_str()
            .unwrap()
            .starts_with("standalone [REDACTED")
    );
    assert_eq!(evidence["logs"][3], "[REDACTED]");
    assert_eq!(evidence["logs"][4], "finished");
    for fragment in [
        prefix,
        token.as_str(),
        suffix,
        builtin.as_str(),
        "key-body-canary",
    ] {
        assert!(!snapshot.contains(fragment));
        assert!(!bundle.contains(fragment));
    }
}

#[test]
fn disabled_stdio_hides_catalog_and_rejects_direct_calls() {
    for toggle in ["AFDESK_B_OFF", "AFDESK_QA_MCP_OFF"] {
        let mut process = command_std_without_git_env(env!("CARGO_BIN_EXE_af-desk-server"))
            .arg("qa-mcp")
            .env_remove("AF_B_OFF")
            .env_remove("AFDESK_B_OFF")
            .env_remove("AFDESK_QA_MCP_OFF")
            .env(toggle, "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut input = process.stdin.take().unwrap();
        writeln!(
            input,
            "{}",
            json!({"jsonrpc":"2.0","id":1,"method":"tools/list"})
        )
        .unwrap();
        writeln!(
            input,
            "{}",
            json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"qa_snapshot"}})
        )
        .unwrap();
        drop(input);
        let result = process.wait_with_output().unwrap();
        assert!(result.status.success());
        let replies: Vec<Value> = String::from_utf8(result.stdout)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(replies.len(), 2);
        assert_eq!(replies[0]["result"]["tools"], json!([]));
        assert_eq!(replies[1]["error"]["code"], -32602);
    }
}
