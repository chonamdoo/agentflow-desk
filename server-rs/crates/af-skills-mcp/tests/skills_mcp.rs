use std::fs;
use std::io::{BufRead, BufReader, Cursor, Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

use af_skill_bundle::lock::{
    SkillLock, SkillLockEntry, SkillRelease, SkillReleaseBody, SkillReleaseFile,
    SkillReleaseProvenance, SkillReleaseSource, SkillReleaseTree, parse_skill_lock_str,
};
use af_skill_bundle::registry::{build_reviewed_registry_with, reviewed_releases};
use af_skill_bundle::tree::sha256_lower_hex;
use af_skills_mcp::publish::parse_cli_args;
use af_skills_mcp::transport::serve_stdio;
use af_skills_mcp::wire::{MCP_PROTOCOL_VERSION, SKILLS_EXTENSION_KEY, SkillsWireState};
use serde_json::{Value, json};

struct FragmentedReader {
    chunks: Vec<Vec<u8>>,
    idx: usize,
    offset: usize,
}

impl Read for FragmentedReader {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        while self.idx < self.chunks.len() {
            let chunk = &self.chunks[self.idx];
            if self.offset < chunk.len() {
                let take = (chunk.len() - self.offset).min(out.len());
                out[..take].copy_from_slice(&chunk[self.offset..self.offset + take]);
                self.offset += take;
                if self.offset == chunk.len() {
                    self.idx += 1;
                    self.offset = 0;
                }
                return Ok(take);
            }
            self.idx += 1;
            self.offset = 0;
        }
        Ok(0)
    }
}

#[test]
fn s1_s2_newline_framing_handles_fragments_batches_and_notifications() {
    let wire = SkillsWireState::from_embedded(None).expect("embedded wire");
    let line1 = json!({"jsonrpc":"2.0","id":1,"method":"ping"}).to_string();
    let notif = json!({"jsonrpc":"2.0","method":"notifications/initialized"}).to_string();
    let line2 =
        json!({"jsonrpc":"2.0","id":"two","method":"server/discover","_meta":{"trace":"1"}})
            .to_string();
    let combined = format!("{line1}\n{notif}\n{line2}\n");
    let bytes = combined.into_bytes();

    let mid1 = 11usize;
    let mid2 = bytes.len() / 2;
    let reader = FragmentedReader {
        chunks: vec![
            bytes[..mid1].to_vec(),
            bytes[mid1..mid2].to_vec(),
            bytes[mid2..].to_vec(),
        ],
        idx: 0,
        offset: 0,
    };

    let mut out = Vec::new();
    serve_stdio(&wire, reader, &mut out).expect("serve stdio");
    let text = String::from_utf8(out).expect("utf8");
    assert!(!text.contains("Content-Length"));
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 2);

    let r1: Value = serde_json::from_str(lines[0]).expect("json 1");
    assert_eq!(r1["id"], 1);
    let r2: Value = serde_json::from_str(lines[1]).expect("json 2");
    assert_eq!(r2["id"], "two");
    assert_eq!(r2["result"]["protocolVersion"], MCP_PROTOCOL_VERSION);
}

#[test]
fn s3_through_s8_s11_protocol_contract_and_error_codes() {
    let wire = SkillsWireState::from_embedded(None).expect("embedded wire");

    let disc = wire
        .dispatch_request(
            &json!({"jsonrpc":"2.0","id":1,"method":"server/discover","_meta":{"k":"v"}}),
        )
        .expect("discover");
    assert_eq!(disc["result"]["serverInfo"]["name"], "desk-skills");
    assert!(disc["result"]["capabilities"]["resources"].is_object());
    assert!(disc["result"]["capabilities"]["extensions"][SKILLS_EXTENSION_KEY].is_object());
    assert!(
        disc["result"]["capabilities"]["extensions"][SKILLS_EXTENSION_KEY]
            .get("directoryRead")
            .is_none()
    );
    assert!(disc["result"]["capabilities"].get("tools").is_none());

    let init = wire
        .dispatch_request(&json!({"jsonrpc":"2.0","id":2,"method":"initialize"}))
        .expect("init");
    assert_eq!(init["result"]["protocolVersion"], MCP_PROTOCOL_VERSION);

    let list = wire
        .dispatch_request(&json!({"jsonrpc":"2.0","id":3,"method":"skills/list"}))
        .expect("skills/list");
    let skills = list["result"]["skills"].as_array().expect("skills array");
    assert_eq!(skills.len(), 1);
    let uri = skills[0]["uri"].as_str().expect("uri");
    assert_eq!(uri, "skill://desk/qa-summary/1.0.0/SKILL.md");
    assert_eq!(
        skills[0]["files"][0]["digest"],
        "sha256:71be67d1972f1e344e8ed802190d03f58fb9640a1d594d1a06df5bb293973382"
    );

    let got = wire
        .dispatch_request(
            &json!({"jsonrpc":"2.0","id":4,"method":"skills/get","params":{"uri":uri}}),
        )
        .expect("skills/get");
    assert_eq!(got["result"]["resultType"], "inline");
    assert_eq!(got["result"]["ttlMs"], 300_000);
    assert_eq!(got["result"]["cacheScope"], "session");
    assert_eq!(got["result"]["skill"]["manifest"]["name"], "qa-summary");

    let res_list = wire
        .dispatch_request(&json!({"jsonrpc":"2.0","id":5,"method":"resources/list"}))
        .expect("resources/list");
    assert_eq!(res_list["result"]["resources"][0]["uri"], uri);

    let tmpl = wire
        .dispatch_request(&json!({"jsonrpc":"2.0","id":6,"method":"resources/templates/list"}))
        .expect("templates");
    assert_eq!(
        tmpl["result"]["resourceTemplates"]
            .as_array()
            .expect("arr")
            .len(),
        0
    );

    let read_ok = wire
        .dispatch_request(
            &json!({"jsonrpc":"2.0","id":7,"method":"resources/read","params":{"uri":uri}}),
        )
        .expect("read");
    let text = read_ok["result"]["contents"][0]["text"]
        .as_str()
        .expect("text");
    assert_eq!(
        sha256_lower_hex(text.as_bytes()),
        "71be67d1972f1e344e8ed802190d03f58fb9640a1d594d1a06df5bb293973382"
    );

    let bad_alias = wire
        .dispatch_request(&json!({
            "jsonrpc":"2.0","id":8,"method":"skills/get",
            "params":{"uri":"skill://desk/qa%2dsummary/1.0.0/SKILL.md"}
        }))
        .expect("alias");
    assert_eq!(bad_alias["error"]["code"], -32602);

    let unapproved_read = wire
        .dispatch_request(&json!({
            "jsonrpc":"2.0","id":9,"method":"resources/read",
            "params":{"uri":"skill://desk/qa-summary/1.0.0/helper.sh"}
        }))
        .expect("unapproved");
    assert_eq!(unapproved_read["error"]["code"], -32602);

    let unsupported = wire
        .dispatch_request(&json!({"jsonrpc":"2.0","id":10,"method":"tools/list"}))
        .expect("tools/list");
    assert_eq!(unsupported["error"]["code"], -32601);
}

#[test]
fn s5_pagination_cursor_iterates_all_published_skills() {
    let second_bytes: &'static [u8] = b"---\nname: qa-audit\ndescription: Second read-only QA audit skill.\nlicense: MIT\nmetadata:\n  version: \"1.0.0\"\n---\n\n# QA Audit\n";
    let second_sha = sha256_lower_hex(second_bytes);
    let second_parsed =
        af_skill_bundle::skill_md::parse_desk_skill_md(second_bytes).expect("parse second");
    let second_tree = af_skill_bundle::tree::compute_desk_tree_v1(&[(
        "SKILL.md".to_string(),
        second_bytes.len() as u64,
        second_sha.clone(),
    )]);
    let base = &reviewed_releases().expect("base")[0];
    let second_release = SkillRelease {
        version: "1.0.0".to_string(),
        source: SkillReleaseSource {
            path: "skills/desk/qa-audit/1.0.0".to_string(),
            base_commit: base.release.source.base_commit.clone(),
        },
        files: vec![SkillReleaseFile {
            rel_path: "SKILL.md".to_string(),
            sha256: second_sha,
            bytes: second_bytes.len() as u64,
        }],
        tree: SkillReleaseTree {
            algo: "desk-tree-v1".to_string(),
            sha256: second_tree,
        },
        body: SkillReleaseBody {
            algo: "desk-body-v1".to_string(),
            sha256: second_parsed.body_sha256.clone(),
            bytes: second_parsed.body_bytes as u64,
        },
        tool_policy: vec![],
        license: "MIT".to_string(),
        provenance: SkillReleaseProvenance {
            origin: "agentflow-desk".to_string(),
            upstream: None,
        },
        revoked: false,
    };
    let synth_lock = SkillLock {
        schema: 1,
        skills: vec![
            SkillLockEntry {
                id: base.id.clone(),
                tier: "desk".to_string(),
                releases: vec![base.release.clone()],
            },
            SkillLockEntry {
                id: "qa-audit".to_string(),
                tier: "desk".to_string(),
                releases: vec![second_release],
            },
        ],
    };
    let releases = build_reviewed_registry_with(&synth_lock, |id, _| match id {
        "qa-summary" => Some(base.raw_skill_md),
        "qa-audit" => Some(second_bytes),
        _ => None,
    })
    .expect("two releases");

    let wire = SkillsWireState::from_releases(
        &releases,
        &[
            ("qa-summary".to_string(), "1.0.0".to_string()),
            ("qa-audit".to_string(), "1.0.0".to_string()),
        ],
        None,
        1,
    )
    .expect("wire");

    let p1 = wire
        .dispatch_request(&json!({"jsonrpc":"2.0","id":1,"method":"skills/list"}))
        .expect("page 1");
    assert_eq!(p1["result"]["skills"].as_array().expect("s1").len(), 1);
    assert_eq!(p1["result"]["skills"][0]["name"], "qa-summary");
    let cursor = p1["result"]["nextCursor"]
        .as_str()
        .expect("nextCursor")
        .to_string();

    let p2 = wire
        .dispatch_request(
            &json!({"jsonrpc":"2.0","id":2,"method":"skills/list","params":{"cursor":cursor}}),
        )
        .expect("page 2");
    assert_eq!(p2["result"]["skills"].as_array().expect("s2").len(), 1);
    assert_eq!(p2["result"]["skills"][0]["name"], "qa-audit");
    assert!(p2["result"].get("nextCursor").is_none());

    let null_id_resp = wire
        .dispatch_request(&json!({"jsonrpc":"2.0","id":null,"method":"ping"}))
        .expect("null id must return error, not be dropped as notification");
    assert_eq!(null_id_resp["error"]["code"], -32600);
}

#[test]
fn s5_pagination_cursor_single_item_page() {
    let wire = SkillsWireState::from_embedded(None)
        .expect("embedded")
        .with_page_size(1);
    let page = wire
        .dispatch_request(&json!({"jsonrpc":"2.0","id":1,"method":"skills/list"}))
        .expect("page");
    assert_eq!(page["result"]["skills"].as_array().expect("s").len(), 1);
    assert!(page["result"].get("nextCursor").is_none());
}

#[test]
fn s9_startup_refuses_revoked_tampered_empty_and_unknown_only() {
    let releases = reviewed_releases().expect("releases");
    assert!(
        SkillsWireState::from_releases(
            releases,
            &[("qa-summary".to_string(), "1.0.0".to_string())],
            Some("missing-skill"),
            50,
        )
        .is_err()
    );

    let mut revoked = releases.to_vec();
    revoked[0].release.revoked = true;
    assert!(
        SkillsWireState::from_releases(
            &revoked,
            &[("qa-summary".to_string(), "1.0.0".to_string())],
            None,
            50,
        )
        .is_err()
    );

    assert!(
        SkillsWireState::from_releases(releases, &[], None, 50).is_err(),
        "empty publish list must refuse startup"
    );

    let lock_raw = fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../skills/skills.lock.json"),
    )
    .expect("lock");
    let lock = parse_skill_lock_str(&lock_raw).expect("parse lock");
    assert!(build_reviewed_registry_with(&lock, |_, _| Some(b"1-byte-tamper")).is_err());

    assert!(parse_cli_args(&["--lock".to_string(), "foo.json".to_string()]).is_err());
    assert_eq!(
        parse_cli_args(&["--only".to_string(), "qa-summary".to_string()]).expect("--only"),
        Some("qa-summary".to_string())
    );
}

#[test]
fn s10_spawned_desk_skills_binary_runs_in_isolated_empty_cwd_and_fake_home() {
    let uniq = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let isolated =
        std::env::temp_dir().join(format!("desk-skills-s10-{}-{uniq}", std::process::id()));
    let empty_cwd = isolated.join("empty-cwd");
    let fake_home = isolated.join("fake-home");
    fs::create_dir_all(&empty_cwd).expect("cwd");
    fs::create_dir_all(&fake_home).expect("home");

    let bin = env!("CARGO_BIN_EXE_desk-skills");
    let mut child = Command::new(bin)
        .current_dir(&empty_cwd)
        .env_clear()
        .env("HOME", &fake_home)
        .env("PATH", "/usr/bin:/bin")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn desk-skills");

    {
        let mut stdin = child.stdin.take().expect("stdin");
        let reqs = format!(
            "{}\n{}\n",
            json!({"jsonrpc":"2.0","id":1,"method":"server/discover"}),
            json!({"jsonrpc":"2.0","id":2,"method":"resources/read","params":{"uri":"skill://desk/qa-summary/1.0.0/SKILL.md"}})
        );
        stdin.write_all(reqs.as_bytes()).expect("write stdin");
    }

    let output = child.wait_with_output().expect("wait output");
    assert!(
        output.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut reader = BufReader::new(Cursor::new(output.stdout));
    let mut line1 = String::new();
    let mut line2 = String::new();
    reader.read_line(&mut line1).expect("line1");
    reader.read_line(&mut line2).expect("line2");
    let v1: Value = serde_json::from_str(&line1).expect("v1");
    let v2: Value = serde_json::from_str(&line2).expect("v2");
    assert_eq!(v1["result"]["serverInfo"]["name"], "desk-skills");
    assert!(
        v2["result"]["contents"][0]["text"]
            .as_str()
            .expect("text")
            .contains("# QA 요약 (`qa-summary`)")
    );

    let _ = fs::remove_dir_all(&isolated);
}

#[test]
fn dependency_direction_guards_keep_mcp_isolated_from_desk_db_and_network() {
    let cargo_toml =
        fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml"))
            .expect("Cargo.toml");
    for forbidden in ["af-desk-db", "af-desk-server", "rusqlite", "hyper", "tokio"] {
        assert!(
            !cargo_toml.contains(forbidden),
            "af-skills-mcp Cargo.toml must not depend on {forbidden}"
        );
    }

    let wire_file =
        fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/wire.rs"))
            .expect("wire.rs");
    assert!(wire_file.contains(SKILLS_EXTENSION_KEY));

    let workspace_crates_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    for crate_name in ["af-desk-db", "af-desk-server", "af-redact"] {
        let src_dir = workspace_crates_dir.join(crate_name).join("src");
        let mut stack = vec![src_dir];
        while let Some(dir) = stack.pop() {
            if !dir.is_dir() {
                continue;
            }
            for entry in fs::read_dir(&dir).expect("read_dir") {
                let path = entry.expect("entry").path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
                    let body = fs::read_to_string(&path).expect("read rs");
                    assert!(
                        !body.contains("io.modelcontextprotocol/skills"),
                        "{} must not contain SEP-2640 skills extension key",
                        path.display()
                    );
                }
            }
        }
    }
}
