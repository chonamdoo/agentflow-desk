#![forbid(unsafe_code)]

#[path = "common/codemode.rs"]
mod codemode;

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};

use af_desk_server::mcp_contract::{
    validate_codemode_tool_descriptor, validate_dual_payload_tool_call_result,
};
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
                    config[key] = serde_json::from_str(value).unwrap();
                }
            }
            config.get("command")?;
            Some(config)
        }
        "agy" => record["stdin"].as_array()?.iter().find_map(|line| {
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
        let mut child = Command::new(config["command"].as_str().unwrap())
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
        let init = client.rpc("initialize",json!({"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"qa-e2e","version":"1"}}));
        assert_eq!(init["serverInfo"]["name"], "afdesk_qa");
        client.tools = client.rpc("tools/list", json!({}))["tools"]
            .as_array()
            .unwrap()
            .clone();
        assert_eq!(client.tools.len(), 6);
        for t in &client.tools {
            validate_codemode_tool_descriptor(t, t["name"].as_str().unwrap()).unwrap();
            let name = t["name"].as_str().unwrap();
            let read = matches!(name, "qa_snapshot" | "qa_replay");
            assert_eq!(
                t["annotations"],
                json!({"readOnlyHint":read,"destructiveHint":name=="qa_act","idempotentHint":read,"openWorldHint":false})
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
    assert_eq!(
        client.call("qa_replay", args.clone(), false)["operations"],
        2
    );
    let mut corrupt = evidence;
    corrupt["entries"][0]["sha256"] = json!("0".repeat(64));
    let mut forged = args.clone();
    let bytes = corrupt.to_string();
    forged["cache_sha256"] = json!(format!("{:x}", Sha256::digest(bytes.as_bytes())));
    forged["bundle_json"] = json!(bytes);
    client.call("qa_replay", forged, true);
    let mut wrong = args;
    wrong["lease_id"] = json!("other-lease");
    client.call("qa_replay", wrong, true);
    stopped
}

fn runner() -> PathBuf {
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

fn strict_proofs(root: &Path, stopped: &Value) {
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
        } else {
            assert_eq!(
                serde_json::from_slice::<Value>(&output.stdout).unwrap()["operations"],
                2
            );
        }
    };
    for flag in ["--strict-cache", "--strict-replay"] {
        run(flag, &journey, None);
        fs::remove_file(&file).unwrap();
        run(flag, &journey, Some("UI_CACHE_MISS"));
        fs::write(&file, bytes).unwrap();
    }
    let duplicate = json!({"surface":"web","kind":"checkbox","testId":"enabled","checked":false});
    journey["steps"][0]["ui"]["nodes"] = json!([duplicate, duplicate]);
    run("--strict-cache", &journey, Some("TargetAmbiguous"));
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
    for provider in ["claude", "codex", "agy"] {
        for off in [false, true] {
            let dir = root.join(format!("{provider}-{off}"));
            fs::create_dir(&dir).unwrap();
            let (fake, record) = write_recording_fake_provider(&dir, provider, false);
            let server = spawn_server_subprocess(
                &dir,
                Some(&fake),
                &[
                    ("AFDESK_B_OFF", off.then_some("1")),
                    ("AFDESK_QA_MCP_OFF", None),
                ],
            )
            .await;
            assert!(server.data_dir.is_dir());
            send_provider_task(&dir, &server, provider, "Inspect the QA recording").await;
            let captured = wait_for_record_file(&record).await;
            let config = provider_command(provider, &captured);
            assert_eq!(config.is_none(), off, "{provider} off={off}");
            if off && provider == "agy" {
                let (_, stopped) = baseline.as_ref().unwrap();
                strict_proofs(&dir, stopped);
            }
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
        let mut process = Command::new(env!("CARGO_BIN_EXE_af-desk-server"))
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
