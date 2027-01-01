use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{BufRead, BufReader, Cursor, Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use af_skill_bundle::auto_resolve::affinity_skill_ids;
use af_skill_bundle::lock::{
    SkillLock, SkillLockEntry, SkillRelease, SkillReleaseBody, SkillReleaseFile,
    SkillReleaseProvenance, SkillReleaseSource, SkillReleaseTree, parse_skill_lock_str,
};
use af_skill_bundle::registry::{build_reviewed_registry_with, reviewed_releases};
use af_skill_bundle::tree::sha256_lower_hex;
#[cfg(feature = "sep2640-beta")]
use af_skills_mcp::beta_sep2640::{BETA_PROTOCOL_VERSION, SKILLS_EXTENSION_KEY};
use af_skills_mcp::mcp_standard::DEFAULT_STANDARD_PROTOCOL_VERSION;
use af_skills_mcp::publish::{ClientConfigTarget, load_embedded_publish_config, parse_cli_args};
use af_skills_mcp::transport::{MAX_STDIO_LINE_BYTES, serve_stdio};
use af_skills_mcp::wire::{ProtocolMode, SkillsWireState};
use serde_json::{Value, json};

#[path = "../../af-desk-server/src/mcp_contract.rs"]
pub mod mcp_contract;

const QA_SUMMARY_URI: &str = "skill://desk/qa-summary/1.0.0/SKILL.md";
#[cfg(feature = "sep2640-beta")]
const QA_SUMMARY_NATIVE_URI: &str = "skill://desk/releases/1.0.0/qa-summary/SKILL.md";
const QA_SUMMARY_DIGEST: &str =
    "sha256:71be67d1972f1e344e8ed802190d03f58fb9640a1d594d1a06df5bb293973382";

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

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

fn two_skill_wire(mode: ProtocolMode, page_size: usize) -> SkillsWireState {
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
        purged: false,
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

    SkillsWireState::from_releases_with_mode(
        &releases,
        &[
            ("qa-summary".to_string(), "1.0.0".to_string()),
            ("qa-audit".to_string(), "1.0.0".to_string()),
        ],
        None,
        page_size,
        mode,
    )
    .expect("two-skill wire")
}

fn multi_version_wire(mode: ProtocolMode) -> SkillsWireState {
    let v2_bytes: &'static [u8] = b"---\nname: qa-summary\ndescription: Version 2 QA summary skill.\nlicense: MIT\nmetadata:\n  version: \"2.0.0\"\n---\n\n# QA Summary v2\n";
    let v2_sha = sha256_lower_hex(v2_bytes);
    let v2_parsed = af_skill_bundle::skill_md::parse_desk_skill_md(v2_bytes).expect("parse v2");
    let v2_tree = af_skill_bundle::tree::compute_desk_tree_v1(&[(
        "SKILL.md".to_string(),
        v2_bytes.len() as u64,
        v2_sha.clone(),
    )]);
    let base = &reviewed_releases().expect("base")[0];
    let v2_release = SkillRelease {
        version: "2.0.0".to_string(),
        source: SkillReleaseSource {
            path: "skills/desk/qa-summary/2.0.0".to_string(),
            base_commit: base.release.source.base_commit.clone(),
        },
        files: vec![SkillReleaseFile {
            rel_path: "SKILL.md".to_string(),
            sha256: v2_sha,
            bytes: v2_bytes.len() as u64,
        }],
        tree: SkillReleaseTree {
            algo: "desk-tree-v1".to_string(),
            sha256: v2_tree,
        },
        body: SkillReleaseBody {
            algo: "desk-body-v1".to_string(),
            sha256: v2_parsed.body_sha256.clone(),
            bytes: v2_parsed.body_bytes as u64,
        },
        tool_policy: vec![],
        license: "MIT".to_string(),
        provenance: SkillReleaseProvenance {
            origin: "agentflow-desk".to_string(),
            upstream: None,
        },
        revoked: false,
        purged: false,
    };
    let synth_lock = SkillLock {
        schema: 1,
        skills: vec![SkillLockEntry {
            id: base.id.clone(),
            tier: "desk".to_string(),
            releases: vec![base.release.clone(), v2_release],
        }],
    };
    let releases = build_reviewed_registry_with(&synth_lock, |id, ver| match (id, ver) {
        ("qa-summary", "1.0.0") => Some(base.raw_skill_md),
        ("qa-summary", "2.0.0") => Some(v2_bytes),
        _ => None,
    })
    .expect("two versions");

    SkillsWireState::from_releases_with_mode(
        &releases,
        &[
            ("qa-summary".to_string(), "1.0.0".to_string()),
            ("qa-summary".to_string(), "2.0.0".to_string()),
        ],
        None,
        50,
        mode,
    )
    .expect("multi-version wire")
}

#[test]
fn s1_s2_newline_framing_handles_fragments_batches_and_notifications() {
    let wire = SkillsWireState::from_embedded(None).expect("embedded wire");
    let line1 = json!({"jsonrpc":"2.0","id":1,"method":"ping"}).to_string();
    let notif = json!({"jsonrpc":"2.0","method":"notifications/initialized"}).to_string();
    let line2 = json!({
        "jsonrpc":"2.0",
        "id":"two",
        "method":"initialize",
        "params":{"protocolVersion": DEFAULT_STANDARD_PROTOCOL_VERSION},
        "_meta":{"trace":"1"}
    })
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
    assert_eq!(
        r2["result"]["protocolVersion"],
        DEFAULT_STANDARD_PROTOCOL_VERSION
    );

    let null_id_resp = wire
        .dispatch_request(&json!({"jsonrpc":"2.0","id":null,"method":"ping"}))
        .expect("null id must return error, not be dropped as notification");
    assert_eq!(null_id_resp["error"]["code"], -32600);
}

struct RepeatingNoNewlineReader {
    remaining: usize,
    total_read: Arc<AtomicUsize>,
}

impl Read for RepeatingNoNewlineReader {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        if self.remaining == 0 {
            return Ok(0);
        }
        let take = self.remaining.min(out.len());
        out[..take].fill(b'a');
        self.remaining -= take;
        self.total_read.fetch_add(take, Ordering::SeqCst);
        Ok(take)
    }
}

struct TrackingWriter {
    buf: Vec<u8>,
    total_read: Arc<AtomicUsize>,
    first_write_at_read: Option<usize>,
}

impl Write for TrackingWriter {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        if !data.is_empty() && self.first_write_at_read.is_none() {
            self.first_write_at_read = Some(self.total_read.load(Ordering::SeqCst));
        }
        self.buf.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn build_exact_stdio_ping(target_len: usize, id: u64) -> Vec<u8> {
    let prefix = format!("{{\"jsonrpc\":\"2.0\",\"id\":{id},\"method\":\"ping\"}}");
    let bytes = prefix.as_bytes();
    assert!(target_len >= bytes.len());
    let mut out = Vec::with_capacity(target_len);
    out.extend_from_slice(&bytes[..bytes.len() - 1]);
    out.resize(target_len - 1, b' ');
    out.push(b'}');
    assert_eq!(out.len(), target_len);
    out
}

#[test]
fn stdio_transport_enforces_max_line_cap_without_oom_and_recovers() {
    let wire = SkillsWireState::from_embedded(None).expect("embedded wire");

    let mut exact_lf = build_exact_stdio_ping(MAX_STDIO_LINE_BYTES, 10);
    exact_lf.push(b'\n');
    let mut exact_out = Vec::new();
    serve_stdio(&wire, Cursor::new(exact_lf), &mut exact_out).expect("exact lf");
    let exact_resp: Value =
        serde_json::from_str(std::str::from_utf8(&exact_out).expect("utf8").trim())
            .expect("exact json");
    assert_eq!(exact_resp["id"], 10);
    assert_eq!(exact_resp["result"], json!({}));

    let mut exact_cr_chunk = build_exact_stdio_ping(MAX_STDIO_LINE_BYTES, 11);
    exact_cr_chunk.push(b'\r');
    let crlf_reader = FragmentedReader {
        chunks: vec![exact_cr_chunk, b"\n".to_vec()],
        idx: 0,
        offset: 0,
    };
    let mut crlf_out = Vec::new();
    serve_stdio(&wire, crlf_reader, &mut crlf_out).expect("exact crlf");
    let crlf_resp: Value =
        serde_json::from_str(std::str::from_utf8(&crlf_out).expect("utf8").trim())
            .expect("crlf json");
    assert_eq!(crlf_resp["id"], 11);
    assert_eq!(crlf_resp["result"], json!({}));

    let mut over_then_valid = vec![b'x'; MAX_STDIO_LINE_BYTES + 1];
    over_then_valid.push(b'\n');
    over_then_valid.extend_from_slice(br#"{"jsonrpc":"2.0","id":42,"method":"ping"}"#);
    over_then_valid.push(b'\n');
    let mut recovery_out = Vec::new();
    serve_stdio(&wire, Cursor::new(over_then_valid), &mut recovery_out).expect("recovery");
    let recovery_text = String::from_utf8(recovery_out).expect("utf8");
    let recovery_lines: Vec<&str> = recovery_text.lines().collect();
    assert_eq!(recovery_lines.len(), 2, "out={recovery_text}");
    let err_line: Value = serde_json::from_str(recovery_lines[0]).expect("err json");
    assert_eq!(err_line["id"], Value::Null);
    assert_eq!(err_line["error"]["code"], -32600);
    assert!(
        err_line["error"]["message"]
            .as_str()
            .unwrap_or_default()
            .contains(&MAX_STDIO_LINE_BYTES.to_string())
    );
    let ok_line: Value = serde_json::from_str(recovery_lines[1]).expect("ok json");
    assert_eq!(ok_line["id"], 42);
    assert_eq!(ok_line["result"], json!({}));

    let stream_len = MAX_STDIO_LINE_BYTES * 8;
    let total_read = Arc::new(AtomicUsize::new(0));
    let unbounded_reader = RepeatingNoNewlineReader {
        remaining: stream_len,
        total_read: Arc::clone(&total_read),
    };
    let mut writer = TrackingWriter {
        buf: Vec::new(),
        total_read: Arc::clone(&total_read),
        first_write_at_read: None,
    };
    serve_stdio(&wire, unbounded_reader, &mut writer).expect("serve unbounded");
    let first_write = writer
        .first_write_at_read
        .expect("oversized line must emit error");
    assert!(
        first_write <= MAX_STDIO_LINE_BYTES + 4096,
        "error must be emitted as soon as cap is crossed (at {first_write} bytes), not after buffering {stream_len} bytes"
    );
    let unbounded_text = String::from_utf8(writer.buf).expect("utf8");
    let unbounded_lines: Vec<&str> = unbounded_text.lines().collect();
    assert_eq!(unbounded_lines.len(), 1, "out={unbounded_text}");
    let unbounded_err: Value = serde_json::from_str(unbounded_lines[0]).expect("err json");
    assert_eq!(unbounded_err["id"], Value::Null);
    assert_eq!(unbounded_err["error"]["code"], -32600);

    let bin = env!("CARGO_BIN_EXE_desk-skills");
    let mut child = Command::new(bin)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn desk-skills");
    {
        let mut stdin = child.stdin.take().expect("stdin");
        let mut oversized_proc_line = vec![b'z'; MAX_STDIO_LINE_BYTES + 64];
        oversized_proc_line.push(b'\n');
        stdin
            .write_all(&oversized_proc_line)
            .expect("write oversized");
        stdin
            .write_all(br#"{"jsonrpc":"2.0","id":99,"method":"ping"}"#)
            .expect("write ping");
        stdin.write_all(b"\n").expect("write nl");
    }
    let out = child.wait_with_output().expect("wait desk-skills");
    assert!(
        out.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let proc_text = String::from_utf8(out.stdout).expect("proc utf8");
    let proc_lines: Vec<&str> = proc_text.lines().collect();
    assert_eq!(proc_lines.len(), 2, "proc_out={proc_text}");
    let proc_err: Value = serde_json::from_str(proc_lines[0]).expect("proc err");
    assert_eq!(proc_err["error"]["code"], -32600);
    let proc_ok: Value = serde_json::from_str(proc_lines[1]).expect("proc ok");
    assert_eq!(proc_ok["id"], 99);
    assert_eq!(proc_ok["result"], json!({}));
}

#[cfg(feature = "sep2640-beta")]
#[test]
fn sep2640_only_mode_preserves_strict_zero_tools_contract() {
    let wire =
        SkillsWireState::from_embedded_with_mode(None, ProtocolMode::Sep2640Only).expect("wire");

    let disc = wire
        .dispatch_request(
            &json!({"jsonrpc":"2.0","id":1,"method":"server/discover","_meta":{"k":"v"}}),
        )
        .expect("discover");
    assert_eq!(disc["result"]["resultType"], "complete");
    assert_eq!(
        disc["result"]["supportedVersions"],
        json!([BETA_PROTOCOL_VERSION])
    );
    assert_eq!(
        disc["result"]["_meta"]["io.modelcontextprotocol/serverInfo"]["name"],
        "desk-skills"
    );
    assert_eq!(disc["result"]["cacheScope"], "public");
    assert!(disc["result"]["ttlMs"].is_u64());
    assert!(disc["result"]["capabilities"]["resources"].is_object());
    assert!(disc["result"]["capabilities"]["extensions"][SKILLS_EXTENSION_KEY].is_object());
    assert!(
        disc["result"]["capabilities"]["extensions"][SKILLS_EXTENSION_KEY]
            .get("directoryRead")
            .is_none()
    );
    assert!(disc["result"]["capabilities"].get("tools").is_none());
    assert!(disc["result"]["capabilities"].get("prompts").is_none());

    let init = wire
        .dispatch_request(&json!({"jsonrpc":"2.0","id":2,"method":"initialize"}))
        .expect("init");
    assert_eq!(init["result"]["protocolVersion"], BETA_PROTOCOL_VERSION);
    assert!(init["result"]["capabilities"].get("tools").is_none());

    let expected_total = load_embedded_publish_config()
        .expect("publish config")
        .len();
    let mut all_skills = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let params = match &cursor {
            Some(c) => json!({"cursor": c}),
            None => json!({}),
        };
        let list = wire
            .dispatch_request(
                &json!({"jsonrpc":"2.0","id":3,"method":"skills/list","params":params}),
            )
            .expect("skills/list");
        assert_eq!(list["result"]["resultType"], "complete");
        let page = list["result"]["skills"].as_array().expect("skills array");
        all_skills.extend(page.iter().cloned());
        cursor = list["result"]
            .get("nextCursor")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(all_skills.len(), expected_total);
    assert_eq!(all_skills[0]["uri"], QA_SUMMARY_NATIVE_URI);
    assert_eq!(all_skills[0]["resources"][0]["digest"], QA_SUMMARY_DIGEST);

    let got = wire
        .dispatch_request(&json!({
            "jsonrpc":"2.0","id":4,"method":"skills/get",
            "params":{"uri":QA_SUMMARY_NATIVE_URI}
        }))
        .expect("skills/get");
    assert_eq!(got["result"]["resultType"], "complete");
    assert_eq!(got["result"]["ttlMs"], 300_000);
    assert_eq!(got["result"]["cacheScope"], "public");
    assert_eq!(got["result"]["skill"]["frontmatter"]["name"], "qa-summary");

    let legacy_uri_get = wire
        .dispatch_request(&json!({
            "jsonrpc":"2.0","id":5,"method":"skills/get",
            "params":{"uri":QA_SUMMARY_URI}
        }))
        .expect("legacy uri");
    assert_eq!(legacy_uri_get["error"]["code"], -32602);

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

    let unsupported_tools = wire
        .dispatch_request(&json!({"jsonrpc":"2.0","id":10,"method":"tools/list"}))
        .expect("tools/list");
    assert_eq!(unsupported_tools["error"]["code"], -32601);

    let unsupported_prompts = wire
        .dispatch_request(&json!({"jsonrpc":"2.0","id":11,"method":"prompts/list"}))
        .expect("prompts/list");
    assert_eq!(unsupported_prompts["error"]["code"], -32601);
}

#[test]
fn unified_mode_gives_claude_codex_and_agy_identical_verified_skills() {
    let wire = SkillsWireState::from_embedded(None).expect("embedded wire");

    let init_default = wire
        .dispatch_request(&json!({
            "jsonrpc":"2.0",
            "id":0,
            "method":"initialize"
        }))
        .expect("init default");
    assert_eq!(
        init_default["result"]["protocolVersion"],
        DEFAULT_STANDARD_PROTOCOL_VERSION
    );

    for client_ver in ["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"] {
        let init = wire
            .dispatch_request(&json!({
                "jsonrpc":"2.0",
                "id":1,
                "method":"initialize",
                "params":{"protocolVersion": client_ver}
            }))
            .expect("init");
        assert_eq!(init["result"]["protocolVersion"], client_ver);
        assert!(init["result"]["capabilities"]["tools"].is_object());
        assert!(init["result"]["capabilities"]["prompts"].is_object());
        assert!(init["result"]["capabilities"]["resources"].is_object());
    }

    #[cfg(feature = "sep2640-beta")]
    {
        let init_beta = wire
            .dispatch_request(&json!({
                "jsonrpc":"2.0",
                "id":2,
                "method":"initialize",
                "params":{"protocolVersion": BETA_PROTOCOL_VERSION}
            }))
            .expect("init beta");
        assert_eq!(
            init_beta["result"]["protocolVersion"],
            BETA_PROTOCOL_VERSION
        );
        assert!(
            init_beta["result"]["capabilities"]["extensions"][SKILLS_EXTENSION_KEY].is_object()
        );
    }

    let tools_list = wire
        .dispatch_request(&json!({"jsonrpc":"2.0","id":3,"method":"tools/list"}))
        .expect("tools/list");
    let tools = tools_list["result"]["tools"].as_array().expect("tools");
    assert_eq!(tools.len(), 3);
    for tool in tools {
        mcp_contract::validate_codemode_tool_descriptor(tool, tool["name"].as_str().expect("name"))
            .expect("strict skill tool descriptor");
        assert_eq!(tool["annotations"]["readOnlyHint"], true);
        assert_eq!(tool["annotations"]["destructiveHint"], false);
        assert_eq!(tool["annotations"]["idempotentHint"], true);
        assert_eq!(tool["annotations"]["openWorldHint"], false);
    }
    assert_eq!(tools[0]["name"], "skills_list");
    assert_eq!(tools[1]["name"], "skills_get");
    assert_eq!(tools[2]["name"], "search_skills");

    let list_call = wire
        .dispatch_request(&json!({
            "jsonrpc":"2.0",
            "id":4,
            "method":"tools/call",
            "params":{"name":"skills_list","arguments":{}}
        }))
        .expect("skills_list");
    assert_eq!(list_call["result"]["isError"], false);
    let list_structured = &list_call["result"]["structuredContent"];
    let list_text_parsed: Value = serde_json::from_str(
        list_call["result"]["content"][0]["text"]
            .as_str()
            .expect("text"),
    )
    .expect("json text");
    assert_eq!(list_structured, &list_text_parsed);
    assert_eq!(list_structured["skills"][0]["uri"], QA_SUMMARY_URI);
    assert_eq!(
        list_structured["skills"][0]["files"][0]["digest"],
        QA_SUMMARY_DIGEST
    );

    let get_by_uri = wire
        .dispatch_request(&json!({
            "jsonrpc":"2.0",
            "id":5,
            "method":"tools/call",
            "params":{
                "name":"skills_get",
                "arguments":{"uri": QA_SUMMARY_URI, "expectedDigest": QA_SUMMARY_DIGEST}
            }
        }))
        .expect("get by uri");
    let get_by_id = wire
        .dispatch_request(&json!({
            "jsonrpc":"2.0",
            "id":6,
            "method":"tools/call",
            "params":{
                "name":"skills_get",
                "arguments":{"id":"qa-summary","version":"1.0.0"}
            }
        }))
        .expect("get by id");
    let res_read = wire
        .dispatch_request(&json!({
            "jsonrpc":"2.0",
            "id":7,
            "method":"resources/read",
            "params":{"uri": QA_SUMMARY_URI}
        }))
        .expect("resources/read");
    let prompt_get = wire
        .dispatch_request(&json!({
            "jsonrpc":"2.0",
            "id":8,
            "method":"prompts/get",
            "params":{"name":"qa-summary"}
        }))
        .expect("prompts/get");

    assert_eq!(
        get_by_uri["result"]["structuredContent"],
        get_by_id["result"]["structuredContent"]
    );
    let md_from_tool = get_by_uri["result"]["structuredContent"]["skill"]["files"][0]["text"]
        .as_str()
        .expect("tool md");
    let md_from_resource = res_read["result"]["contents"][0]["text"]
        .as_str()
        .expect("resource md");
    let md_from_prompt = prompt_get["result"]["messages"][0]["content"]["text"]
        .as_str()
        .expect("prompt md");

    assert_eq!(md_from_tool, md_from_resource);
    assert_eq!(md_from_tool, md_from_prompt);
    assert_eq!(
        format!("sha256:{}", sha256_lower_hex(md_from_tool.as_bytes())),
        QA_SUMMARY_DIGEST
    );

    #[cfg(feature = "sep2640-beta")]
    {
        let beta_get = wire
            .dispatch_request(&json!({
                "jsonrpc":"2.0",
                "id":9,
                "method":"skills/get",
                "params":{"uri": QA_SUMMARY_NATIVE_URI}
            }))
            .expect("sep2640 skills/get");
        assert_eq!(
            beta_get["result"]["skill"]["resources"][0]["digest"],
            get_by_uri["result"]["structuredContent"]["skill"]["files"][0]["digest"]
        );
        let beta_read = wire
            .dispatch_request(&json!({
                "jsonrpc":"2.0",
                "id":11,
                "method":"resources/read",
                "params":{"uri": QA_SUMMARY_NATIVE_URI}
            }))
            .expect("native resources/read");
        assert_eq!(beta_read["result"]["contents"][0]["text"], md_from_tool);
    }

    let prompt_with_task = wire
        .dispatch_request(&json!({
            "jsonrpc":"2.0",
            "id":10,
            "method":"prompts/get",
            "params":{"name":"qa-summary","arguments":{"task":"Summarize req-123"}}
        }))
        .expect("prompt with task");
    let task_text = prompt_with_task["result"]["messages"][0]["content"]["text"]
        .as_str()
        .expect("task text");
    assert!(task_text.starts_with(md_from_tool));
    assert!(task_text.contains("Summarize req-123"));
}

#[test]
fn standard_tools_and_prompts_reject_invalid_inputs_and_ambiguous_ids() {
    let wire = SkillsWireState::from_embedded(None).expect("wire");

    for bad_req in [
        json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"unknown_tool"}}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"skills_list","arguments":"bad"}}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"skills_list","arguments":{"unknown":1}}}),
        json!({"jsonrpc":"2.0","id":13,"method":"tools/call","params":{"name":"skills_list","arguments":{"cursor":42}}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"skills_get","arguments":{}}}),
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"skills_get","arguments":{"uri":QA_SUMMARY_URI,"id":"qa-summary"}}}),
        json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"skills_get","arguments":{"uri":"skill://desk/qa%2dsummary/1.0.0/SKILL.md"}}}),
        json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"skills_get","arguments":{"id":"qa-summary","expectedDigest":"sha256:0000"}}}),
        json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"skills_get","arguments":{"id":"qa-summary","extra":"x"}}}),
        json!({"jsonrpc":"2.0","id":9,"method":"prompts/get","params":{"name":"missing-skill"}}),
        json!({"jsonrpc":"2.0","id":10,"method":"prompts/get","params":{"name":"qa-summary","arguments":{"unknown":"x"}}}),
        json!({"jsonrpc":"2.0","id":14,"method":"ping","params":"bad"}),
        json!({"jsonrpc":"2.0","id":15,"method":"initialize","params":123}),
        json!({"jsonrpc":"2.0","id":16,"method":"resources/list","params":[]}),
        json!({"jsonrpc":"2.0","id":19,"method":"resources/read","params":{"uri":"skill://desk/tdd/1.0.0/references/nonexistent.md"}}),
        json!({"jsonrpc":"2.0","id":17,"method":"tools/list","params":null}),
        json!({"jsonrpc":"2.0","id":18,"method":"prompts/list","params":false}),
    ] {
        let resp = wire.dispatch_request(&bad_req).expect("error response");
        assert_eq!(
            resp["error"]["code"], -32602,
            "expected -32602 for {bad_req}"
        );
    }

    let multi = multi_version_wire(ProtocolMode::StandardOnly);
    let ambiguous = multi
        .dispatch_request(&json!({
            "jsonrpc":"2.0",
            "id":11,
            "method":"tools/call",
            "params":{"name":"skills_get","arguments":{"id":"qa-summary"}}
        }))
        .expect("ambiguous");
    assert_eq!(ambiguous["error"]["code"], -32602);

    let pinned_v2 = multi
        .dispatch_request(&json!({
            "jsonrpc":"2.0",
            "id":12,
            "method":"tools/call",
            "params":{"name":"skills_get","arguments":{"id":"qa-summary","version":"2.0.0"}}
        }))
        .expect("v2");
    assert_eq!(
        pinned_v2["result"]["structuredContent"]["skill"]["version"],
        "2.0.0"
    );
}

#[test]
fn published_tool_results_match_the_advertised_strict_schemas() {
    let wire = two_skill_wire(ProtocolMode::StandardOnly, 1);
    let request = |method, params| {
        let reply = wire
            .dispatch_request(&json!({"jsonrpc":"2.0","id":1,"method":method,"params":params}))
            .expect("reply");
        reply
            .get("result")
            .unwrap_or_else(|| panic!("{reply}"))
            .clone()
    };
    let descriptors = request("tools/list", json!({}));
    let call = |name: &str, arguments| {
        let tool = descriptors["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|tool| tool["name"] == name)
            .expect(name);
        mcp_contract::validate_codemode_tool_descriptor(tool, name).expect("descriptor");
        let result = request("tools/call", json!({"name":name,"arguments":arguments}));
        mcp_contract::validate_dual_payload_tool_call_result(&result, &tool["outputSchema"], name)
            .expect("matching result");
        result["structuredContent"].clone()
    };
    let first = call("skills_list", json!({}));
    let cursor = first["nextCursor"].as_str().expect("second page");
    let last = call("skills_list", json!({"cursor":cursor}));
    assert_eq!(last.get("nextCursor"), Some(&Value::Null));
    let skill = call("skills_get", json!({"uri":last["skills"][0]["uri"]}));
    assert!(
        skill["skill"]["files"][0]["text"]
            .as_str()
            .unwrap()
            .contains("# QA Audit")
    );
    assert_eq!(
        call("search_skills", json!({})).get("query"),
        Some(&Value::Null)
    );
    assert_eq!(call("search_skills", json!({"query":"qa"}))["query"], "qa");
}

#[test]
fn pagination_works_uniformly_across_standard_and_beta_endpoints() {
    let wire = two_skill_wire(ProtocolMode::compile_default(), 1);

    let res_p1 = wire
        .dispatch_request(&json!({"jsonrpc":"2.0","id":1,"method":"resources/list"}))
        .expect("res p1");
    let res_cursor = res_p1["result"]["nextCursor"].as_str().expect("res cursor");
    let res_p2 = wire
        .dispatch_request(
            &json!({"jsonrpc":"2.0","id":2,"method":"resources/list","params":{"cursor":res_cursor}}),
        )
        .expect("res p2");
    assert_eq!(
        res_p1["result"]["resources"].as_array().expect("r1").len(),
        1
    );
    assert_eq!(
        res_p2["result"]["resources"].as_array().expect("r2").len(),
        1
    );
    assert!(res_p2["result"].get("nextCursor").is_none());

    let tool_p1 = wire
        .dispatch_request(&json!({
            "jsonrpc":"2.0",
            "id":3,
            "method":"tools/call",
            "params":{"name":"skills_list","arguments":{}}
        }))
        .expect("tool p1");
    let tool_cursor = tool_p1["result"]["structuredContent"]["nextCursor"]
        .as_str()
        .expect("tool cursor");
    let tool_p2 = wire
        .dispatch_request(&json!({
            "jsonrpc":"2.0",
            "id":4,
            "method":"tools/call",
            "params":{"name":"skills_list","arguments":{"cursor":tool_cursor}}
        }))
        .expect("tool p2");
    assert_eq!(
        tool_p1["result"]["structuredContent"]["skills"][0]["name"],
        "qa-summary"
    );
    assert_eq!(
        tool_p2["result"]["structuredContent"]["skills"][0]["name"],
        "qa-audit"
    );
    assert_eq!(
        tool_p2["result"]["structuredContent"].get("nextCursor"),
        Some(&Value::Null)
    );

    let prompt_p1 = wire
        .dispatch_request(&json!({"jsonrpc":"2.0","id":5,"method":"prompts/list"}))
        .expect("prompt p1");
    let prompt_args = prompt_p1["result"]["prompts"][0]["arguments"]
        .as_array()
        .expect("prompt args");
    assert_eq!(prompt_args.len(), 2);
    assert_eq!(prompt_args[0]["name"], "task");
    assert_eq!(prompt_args[1]["name"], "version");
    let prompt_cursor = prompt_p1["result"]["nextCursor"]
        .as_str()
        .expect("prompt cursor");
    let prompt_p2 = wire
        .dispatch_request(
            &json!({"jsonrpc":"2.0","id":6,"method":"prompts/list","params":{"cursor":prompt_cursor}}),
        )
        .expect("prompt p2");
    assert_eq!(prompt_p1["result"]["prompts"][0]["name"], "qa-summary");
    assert_eq!(prompt_p2["result"]["prompts"][0]["name"], "qa-audit");

    #[cfg(feature = "sep2640-beta")]
    {
        let beta_p1 = wire
            .dispatch_request(&json!({"jsonrpc":"2.0","id":7,"method":"skills/list"}))
            .expect("beta p1");
        let beta_cursor = beta_p1["result"]["nextCursor"]
            .as_str()
            .expect("beta cursor");
        let beta_p2 = wire
            .dispatch_request(
                &json!({"jsonrpc":"2.0","id":8,"method":"skills/list","params":{"cursor":beta_cursor}}),
            )
            .expect("beta p2");
        assert_eq!(
            beta_p1["result"]["skills"][0]["frontmatter"]["name"],
            "qa-summary"
        );
        assert_eq!(
            beta_p2["result"]["skills"][0]["frontmatter"]["name"],
            "qa-audit"
        );
        assert!(beta_p2["result"].get("nextCursor").is_none());
    }
}

#[test]
fn runtime_no_beta_mode_removes_all_sep2640_surface_cleanly() {
    let wire =
        SkillsWireState::from_embedded_with_mode(None, ProtocolMode::StandardOnly).expect("wire");

    let init = wire
        .dispatch_request(&json!({"jsonrpc":"2.0","id":1,"method":"initialize"}))
        .expect("init");
    assert_eq!(
        init["result"]["protocolVersion"],
        DEFAULT_STANDARD_PROTOCOL_VERSION
    );
    assert!(init["result"]["capabilities"]["tools"].is_object());
    assert!(init["result"]["capabilities"]["prompts"].is_object());
    assert!(init["result"]["capabilities"]["resources"].is_object());
    assert!(init["result"]["capabilities"].get("extensions").is_none());

    for beta_method in ["server/discover", "skills/list", "skills/get"] {
        let resp = wire
            .dispatch_request(&json!({"jsonrpc":"2.0","id":2,"method":beta_method}))
            .expect("beta method rejected");
        assert_eq!(resp["error"]["code"], -32601);
    }

    let tool_get = wire
        .dispatch_request(&json!({
            "jsonrpc":"2.0",
            "id":3,
            "method":"tools/call",
            "params":{"name":"skills_get","arguments":{"id":"qa-summary"}}
        }))
        .expect("tool get");
    assert_eq!(
        tool_get["result"]["structuredContent"]["skill"]["files"][0]["digest"],
        QA_SUMMARY_DIGEST
    );
}

#[test]
fn s9_startup_refuses_revoked_tampered_empty_and_bad_cli_flags() {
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

    assert!(SkillsWireState::from_releases(releases, &[], None, 50).is_err());

    let lock_raw = fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../skills/skills.lock.json"),
    )
    .expect("lock");
    let lock = parse_skill_lock_str(&lock_raw).expect("parse lock");
    assert!(build_reviewed_registry_with(&lock, |_, _| Some(b"1-byte-tamper")).is_err());

    assert!(parse_cli_args(&["--lock".to_string(), "foo.json".to_string()]).is_err());
    assert!(
        parse_cli_args(&[
            "--no-beta".to_string(),
            "--mode".to_string(),
            "unified".to_string(),
        ])
        .is_err()
    );
    assert!(parse_cli_args(&["--print-config".to_string(), "unknown".to_string()]).is_err());

    let parsed = parse_cli_args(&[
        "--no-beta".to_string(),
        "--only".to_string(),
        "qa-summary".to_string(),
        "--print-config".to_string(),
        "codex".to_string(),
    ])
    .expect("valid cli");
    assert_eq!(parsed.only_id.as_deref(), Some("qa-summary"));
    assert_eq!(parsed.mode, ProtocolMode::StandardOnly);
    assert_eq!(
        parsed.print_config,
        Some(ClientConfigTarget::parse("codex").expect("codex"))
    );

    #[cfg(not(feature = "sep2640-beta"))]
    {
        assert!(parse_cli_args(&["--mode".to_string(), "unified".to_string()]).is_err());
        assert!(parse_cli_args(&["--mode".to_string(), "sep2640-only".to_string()]).is_err());
        assert!(SkillsWireState::from_embedded_with_mode(None, ProtocolMode::Unified).is_err());
        assert!(SkillsWireState::from_embedded_with_mode(None, ProtocolMode::Sep2640Only).is_err());
    }
}

#[test]
fn s10_spawned_desk_skills_binary_supports_unified_no_beta_and_print_config() {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let isolated =
        std::env::temp_dir().join(format!("desk-skills-s10-{}-{seq}", std::process::id()));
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
            "{}\n{}\n{}\n",
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"skills_get","arguments":{"id":"qa-summary"}}}),
            json!({"jsonrpc":"2.0","id":3,"method":"resources/read","params":{"uri":QA_SUMMARY_URI}})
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
    let mut lines = Vec::new();
    for _ in 0..3 {
        let mut line = String::new();
        reader.read_line(&mut line).expect("read line");
        lines.push(serde_json::from_str::<Value>(&line).expect("json line"));
    }
    assert_eq!(lines[0]["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(
        lines[1]["result"]["structuredContent"]["skill"]["files"][0]["text"],
        lines[2]["result"]["contents"][0]["text"]
    );

    let mut no_beta_child = Command::new(bin)
        .arg("--no-beta")
        .current_dir(&empty_cwd)
        .env_clear()
        .env("HOME", &fake_home)
        .env("PATH", "/usr/bin:/bin")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn --no-beta");
    {
        let mut stdin = no_beta_child.stdin.take().expect("stdin");
        let reqs = format!(
            "{}\n{}\n",
            json!({"jsonrpc":"2.0","id":1,"method":"skills/list"}),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"skills_list","arguments":{}}})
        );
        stdin.write_all(reqs.as_bytes()).expect("write");
    }
    let no_beta_out = no_beta_child.wait_with_output().expect("wait no_beta");
    assert!(no_beta_out.status.success());
    let mut nb_reader = BufReader::new(Cursor::new(no_beta_out.stdout));
    let mut nb_l1 = String::new();
    let mut nb_l2 = String::new();
    nb_reader.read_line(&mut nb_l1).expect("nb1");
    nb_reader.read_line(&mut nb_l2).expect("nb2");
    let nb_v1: Value = serde_json::from_str(&nb_l1).expect("nb_v1");
    let nb_v2: Value = serde_json::from_str(&nb_l2).expect("nb_v2");
    assert_eq!(nb_v1["error"]["code"], -32601);
    assert_eq!(
        nb_v2["result"]["structuredContent"]["skills"][0]["uri"],
        QA_SUMMARY_URI
    );

    for client in ["claude", "agy"] {
        let cfg_out = Command::new(bin)
            .args([
                "--no-beta",
                "--only",
                "qa-summary",
                "--print-config",
                client,
            ])
            .output()
            .expect("print-config");
        assert!(cfg_out.status.success());
        let parsed: Value = serde_json::from_slice(&cfg_out.stdout).expect("json config");
        let entry = &parsed["mcpServers"]["desk-skills"];
        assert_eq!(entry["command"], bin);
        let args = entry["args"].as_array().expect("args array");
        if cfg!(feature = "sep2640-beta") {
            assert_eq!(
                *args,
                vec![json!("--no-beta"), json!("--only"), json!("qa-summary")]
            );
        } else {
            assert_eq!(*args, vec![json!("--only"), json!("qa-summary")]);
        }
    }

    let codex_out = Command::new(bin)
        .args([
            "--no-beta",
            "--only",
            "qa-summary",
            "--print-config",
            "codex",
        ])
        .output()
        .expect("print-config codex");
    assert!(codex_out.status.success());
    let codex_stdout = String::from_utf8(codex_out.stdout).expect("codex utf8");
    assert!(codex_stdout.starts_with("[mcp_servers.desk-skills]\n"));
    assert!(codex_stdout.contains(&format!("command = \"{}\"", bin)));
    if cfg!(feature = "sep2640-beta") {
        assert!(codex_stdout.contains("args = [\"--no-beta\",\"--only\",\"qa-summary\"]"));
    } else {
        assert!(codex_stdout.contains("args = [\"--only\",\"qa-summary\"]"));
    }

    #[cfg(feature = "sep2640-beta")]
    {
        let sep_cfg = Command::new(bin)
            .args(["--mode", "sep2640-only", "--print-config", "claude"])
            .output()
            .expect("print-config sep2640");
        assert!(sep_cfg.status.success());
        let parsed: Value = serde_json::from_slice(&sep_cfg.stdout).expect("sep json");
        assert_eq!(
            parsed["mcpServers"]["desk-skills"]["args"],
            json!(["--mode", "sep2640-only"])
        );
    }

    let _ = fs::remove_dir_all(&isolated);
}

#[test]
fn beta_sep2640_and_dependency_boundaries_are_strictly_isolated() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let cargo_toml = fs::read_to_string(manifest_dir.join("Cargo.toml")).expect("Cargo.toml");
    for forbidden in ["af-desk-db", "af-desk-server", "rusqlite", "hyper", "tokio"] {
        assert!(
            !cargo_toml.contains(forbidden),
            "af-skills-mcp Cargo.toml must not depend on {forbidden}"
        );
    }

    let src_dir = manifest_dir.join("src");
    for file in [
        "catalog.rs",
        "http.rs",
        "mcp_standard.rs",
        "wire.rs",
        "publish.rs",
        "transport.rs",
        "main.rs",
        "lib.rs",
    ] {
        let body = fs::read_to_string(src_dir.join(file)).expect("read src file");
        assert!(
            !body.contains("io.modelcontextprotocol/skills"),
            "src/{file} must not contain SEP-2640 extension key"
        );
    }

    let beta_body =
        fs::read_to_string(src_dir.join("beta_sep2640.rs")).expect("read beta_sep2640.rs");
    assert!(beta_body.contains("io.modelcontextprotocol/skills"));

    let workspace_crates_dir = manifest_dir.join("..");
    for crate_name in [
        "af-skill-bundle",
        "af-desk-db",
        "af-desk-server",
        "af-redact",
    ] {
        let crate_src = workspace_crates_dir.join(crate_name).join("src");
        let mut stack = vec![crate_src];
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

#[cfg(feature = "sep2640-beta")]
#[test]
fn native_uris_keep_each_published_version_readable_with_its_own_bytes() {
    let wire = multi_version_wire(ProtocolMode::Unified);
    let mut texts = Vec::new();
    for uri in [
        "skill://desk/releases/1.0.0/qa-summary/SKILL.md",
        "skill://desk/releases/2.0.0/qa-summary/SKILL.md",
    ] {
        let got = wire
            .dispatch_request(
                &json!({"jsonrpc":"2.0","id":2,"method":"skills/get","params":{"uri":uri}}),
            )
            .expect("get");
        let skill = &got["result"]["skill"];
        assert_eq!(skill["uri"], uri);
        let read = wire
            .dispatch_request(
                &json!({"jsonrpc":"2.0","id":3,"method":"resources/read","params":{"uri":uri}}),
            )
            .expect("read");
        let text = read["result"]["contents"][0]["text"]
            .as_str()
            .expect("text");
        assert_eq!(
            skill["resources"][0]["digest"],
            format!("sha256:{}", sha256_lower_hex(text.as_bytes()))
        );
        assert_eq!(skill["resources"][0]["size"], text.len());
        texts.push(text.to_string());
    }
    assert_ne!(texts[0], texts[1]);
    assert!(texts[1].contains("QA Summary v2"));
}

#[test]
fn embedded_lock_publish_config_and_affinities_have_exact_three_way_parity() {
    let releases = reviewed_releases().expect("reviewed releases");
    let mut lock_latest: BTreeMap<&str, &str> = BTreeMap::new();
    for r in releases {
        if !r.release.revoked {
            lock_latest.insert(r.id.as_str(), r.release.version.as_str());
        }
    }
    let lock_ids: BTreeSet<&str> = lock_latest.keys().copied().collect();

    let published = load_embedded_publish_config().expect("publish config");
    let mut pub_map: BTreeMap<&str, &str> = BTreeMap::new();
    for (id, ver) in &published {
        assert!(
            pub_map.insert(id.as_str(), ver.as_str()).is_none(),
            "duplicate skill id in publish.config.json: {id}"
        );
    }
    let pub_ids: BTreeSet<&str> = pub_map.keys().copied().collect();

    let aff_vec = affinity_skill_ids();
    let aff_ids: BTreeSet<&str> = aff_vec.iter().copied().collect();
    assert_eq!(
        aff_vec.len(),
        aff_ids.len(),
        "duplicate skill id in AFFINITIES"
    );

    let missing_pub: Vec<&str> = lock_ids.difference(&pub_ids).copied().collect();
    let extra_pub: Vec<&str> = pub_ids.difference(&lock_ids).copied().collect();
    let missing_aff: Vec<&str> = lock_ids.difference(&aff_ids).copied().collect();
    let extra_aff: Vec<&str> = aff_ids.difference(&lock_ids).copied().collect();
    assert!(
        missing_pub.is_empty() && extra_pub.is_empty(),
        "lock vs publish.config.json drift: missing={missing_pub:?}, extra={extra_pub:?}"
    );
    assert!(
        missing_aff.is_empty() && extra_aff.is_empty(),
        "lock vs AFFINITIES drift: missing={missing_aff:?}, extra={extra_aff:?}"
    );
    for withdrawn_id in ["grilling", "plan-reviewer"] {
        assert!(
            !lock_ids.contains(withdrawn_id),
            "{withdrawn_id} must be revoked in skills.lock.json"
        );
        assert!(
            !pub_ids.contains(withdrawn_id),
            "{withdrawn_id} must be excluded from publish.config.json"
        );
        assert!(
            !aff_ids.contains(withdrawn_id),
            "{withdrawn_id} must be excluded from AFFINITIES"
        );
    }

    for (id, pub_ver) in &pub_map {
        assert_eq!(
            lock_latest.get(id),
            Some(pub_ver),
            "publish.config.json version mismatch for {id}"
        );
    }

    for notice in af_skill_bundle::withdrawn_skills::WITHDRAWN_SKILLS {
        let matching: Vec<_> = releases.iter().filter(|r| r.id == notice.id).collect();
        assert!(
            !matching.is_empty(),
            "withdrawn skill {} must exist in skills.lock.json",
            notice.id
        );
        assert!(
            matching.iter().all(|r| r.release.revoked),
            "every release of withdrawn skill {} must be revoked in skills.lock.json",
            notice.id
        );
    }
    let wire = SkillsWireState::from_embedded(None).expect("embedded wire");
    for withdrawn_id in ["grilling", "plan-reviewer"] {
        let missing = wire
            .dispatch_request(&json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": { "name": "skills_get", "arguments": { "id": withdrawn_id } }
            }))
            .expect("withdrawn skills_get");
        assert_eq!(missing["error"]["code"], -32602, "id={withdrawn_id}");
        let msg = missing["error"]["message"].as_str().unwrap_or("");
        assert!(
            msg.contains("withdrawn") && msg.contains("Replacement:"),
            "withdrawn skills_get must explain reason and replacement for {withdrawn_id}: {msg}"
        );
        let native_missing = wire
            .dispatch_request(&json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "skills/get",
                "params": { "uri": format!("skill://desk/releases/1.0.0/{withdrawn_id}/SKILL.md") }
            }))
            .expect("withdrawn native skills/get");
        assert_eq!(native_missing["error"]["code"], -32602, "id={withdrawn_id}");
        let native_msg = native_missing["error"]["message"].as_str().unwrap_or("");
        assert!(
            native_msg.contains("withdrawn") && native_msg.contains("Replacement:"),
            "withdrawn skills/get must explain reason and replacement for {withdrawn_id}: {native_msg}"
        );
        for uri in [
            format!("skill://desk/{withdrawn_id}/1.0.0/SKILL.md"),
            format!("skill://desk/releases/1.0.0/{withdrawn_id}/SKILL.md"),
        ] {
            let res_missing = wire
                .dispatch_request(&json!({
                    "jsonrpc": "2.0",
                    "id": 4,
                    "method": "resources/read",
                    "params": { "uri": uri }
                }))
                .expect("withdrawn resources/read");
            assert_eq!(res_missing["error"]["code"], -32602, "uri={uri}");
            let res_msg = res_missing["error"]["message"].as_str().unwrap_or("");
            assert!(
                res_msg.contains("withdrawn") && res_msg.contains("Replacement:"),
                "withdrawn resources/read must explain reason and replacement for {uri}: {res_msg}"
            );
        }
    }
    let mut cursor: Option<String> = None;
    let mut listed_ids: BTreeSet<String> = BTreeSet::new();
    loop {
        let params = match &cursor {
            Some(c) => json!({ "name": "skills_list", "arguments": { "cursor": c } }),
            None => json!({ "name": "skills_list", "arguments": {} }),
        };
        let page = wire
            .dispatch_request(&json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": params
            }))
            .expect("skills_list");
        let sc = &page["result"]["structuredContent"];
        for entry in sc["skills"].as_array().expect("skills array") {
            listed_ids.insert(entry["id"].as_str().expect("id").to_string());
        }
        cursor = sc["nextCursor"].as_str().map(str::to_string);
        if cursor.is_none() {
            break;
        }
    }
    assert!(!listed_ids.contains("grilling"));
    assert!(!listed_ids.contains("plan-reviewer"));
    for (id, expected_ver) in [
        ("a2ui-express", "1.0.1"),
        ("app-qa", "1.0.0"),
        ("qa", "1.1.0"),
        ("codebase-gardener", "3.0.0"),
        ("control-desk", "1.0.7"),
        ("deep-research", "1.0.0"),
        ("oncall-repro", "1.0.0"),
    ] {
        let got = wire
            .dispatch_request(&json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": { "name": "skills_get", "arguments": { "id": id } }
            }))
            .expect("skills_get");
        assert_eq!(got["result"]["isError"], false, "id={id}");
        let skill = &got["result"]["structuredContent"]["skill"];
        assert_eq!(skill["id"], id);
        assert_eq!(skill["version"], expected_ver);
        if id == "qa" {
            let files = skill["files"].as_array().expect("files");
            let path = "references/behavior-verification.md";
            assert!(
                files.iter().any(|f| f["relPath"] == path
                    && f["text"].as_str().is_some_and(|body| !body.is_empty()))
            );
            assert!(files.iter().any(|f| f["relPath"] == "SKILL.md"
                && f["text"].as_str().is_some_and(|body| body.contains(path))));
        }
        if id == "control-desk" {
            let files = skill["files"].as_array().expect("files");
            assert!(
                files
                    .iter()
                    .any(|f| f["relPath"] == "references/desk-feature-map.md"),
                "control-desk@1.0.7 must serve references/desk-feature-map.md"
            );
        }
        if id == "codebase-gardener" {
            let files = skill["files"].as_array().expect("files");
            assert_eq!(files.len(), 6);
            let tpl = files
                .iter()
                .find(|f| f["relPath"] == "references/report-template.md")
                .expect("codebase-gardener@3.0.0 must include references/report-template.md");
            let tpl_uri = tpl["uri"].as_str().expect("tpl uri");
            let tpl_read = wire
                .dispatch_request(&json!({
                    "jsonrpc": "2.0",
                    "id": 2,
                    "method": "resources/read",
                    "params": { "uri": tpl_uri }
                }))
                .expect("resources/read report-template.md");
            assert_eq!(
                tpl_read["result"]["contents"][0]["text"], tpl["text"],
                "skills_get and resources/read must serve identical report-template.md bytes"
            );
            let skill_uri = files[0]["uri"].as_str().expect("skill uri");
            let skill_read = wire
                .dispatch_request(&json!({
                    "jsonrpc": "2.0",
                    "id": 3,
                    "method": "resources/read",
                    "params": { "uri": skill_uri }
                }))
                .expect("resources/read SKILL.md");
            assert_eq!(
                skill_read["result"]["contents"][0]["text"], files[0]["text"],
                "skills_get and resources/read must serve identical SKILL.md bytes"
            );
        }
    }
}

#[test]
fn print_config_supports_builtin_aliases_and_custom_clients_via_format() {
    use af_skills_mcp::publish::render_client_config;

    for (raw, expected_id, expects_toml, expects_stdio_type) in [
        ("claude", "claude", false, true),
        ("claude-code", "claude", false, true),
        ("agy", "agy", false, false),
        ("antigravity", "agy", false, false),
        ("codex", "codex", true, false),
    ] {
        let opts = parse_cli_args(&["--print-config".to_string(), raw.to_string()])
            .expect("parse builtin print-config");
        let target = opts.print_config.as_ref().expect("target");
        assert_eq!(target.id(), expected_id);
        let rendered = render_client_config(target, "/bin/desk-skills", &opts);
        if expects_toml {
            assert!(rendered.contains("[mcp_servers.desk-skills]"), "{rendered}");
        } else {
            let parsed: Value = serde_json::from_str(&rendered).expect("valid json config");
            let server = &parsed["mcpServers"]["desk-skills"];
            assert_eq!(server["command"], "/bin/desk-skills");
            assert_eq!(
                server.get("type").is_some(),
                expects_stdio_type,
                "{rendered}"
            );
        }
    }

    assert!(parse_cli_args(&["--print-config".to_string(), "newcli".to_string()]).is_err());
    assert!(parse_cli_args(&["--config-format".to_string(), "json".to_string()]).is_err());
    assert!(
        parse_cli_args(&[
            "--print-config".to_string(),
            "newcli".to_string(),
            "--config-format".to_string(),
            "xml".to_string(),
        ])
        .is_err()
    );

    let custom_json_stdio = parse_cli_args(&[
        "--print-config".to_string(),
        "newcli".to_string(),
        "--config-format".to_string(),
        "json-stdio".to_string(),
    ])
    .expect("custom json-stdio");
    let rendered_stdio: Value = serde_json::from_str(&render_client_config(
        custom_json_stdio.print_config.as_ref().expect("target"),
        "/bin/desk-skills",
        &custom_json_stdio,
    ))
    .expect("json");
    assert_eq!(rendered_stdio["mcpServers"]["desk-skills"]["type"], "stdio");

    let custom_toml_reversed = parse_cli_args(&[
        "--config-format".to_string(),
        "toml".to_string(),
        "--print-config".to_string(),
        "newcli".to_string(),
    ])
    .expect("custom toml reversed");
    let rendered_toml = render_client_config(
        custom_toml_reversed.print_config.as_ref().expect("target"),
        "/bin/desk-skills",
        &custom_toml_reversed,
    );
    assert!(rendered_toml.contains("[mcp_servers.desk-skills]"));

    let overlong_id = "a".repeat(65);
    for invalid_id in ["-leading-dash", "_leading_underscore", overlong_id.as_str()] {
        assert!(
            parse_cli_args(&[
                "--print-config".to_string(),
                invalid_id.to_string(),
                "--config-format".to_string(),
                "json".to_string(),
            ])
            .is_err(),
            "{invalid_id}"
        );
    }
}
