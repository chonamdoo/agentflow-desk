#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use af_skill_bundle::tree::{compute_desk_tree_v1, sha256_lower_hex};
use af_skills_mcp::store_source::StoreSource;
use af_skills_mcp::wire::{ProtocolMode, SkillsWireState};
use serde_json::{Value, json};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn desk_skills_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_desk-skills"))
}

struct TempDir {
    root: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "af-skills-mcp-auto-{label}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("mkdir");
        Self { root }
    }

    fn write(&self, rel: &str, content: &str) {
        let path = self.root.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("parent");
        }
        fs::write(path, content).expect("write");
    }

    fn git(&self, args: &[&str]) {
        let out = Command::new("git")
            .current_dir(&self.root)
            .args(args)
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.com")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.com")
            .output()
            .expect("git");
        assert!(
            out.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn mcp_search_skills_ranks_by_stacks_and_records_server_side_receipts() {
    let dir = TempDir::new("mcp-receipts");
    let log_path = dir.root.join("receipts.jsonl");
    let wire = SkillsWireState::from_embedded(None)
        .expect("wire")
        .with_receipt_log(log_path.clone());

    let search = wire
        .dispatch_request(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "search_skills",
                "arguments": {
                    "stacks": ["kotlin", "android", "compose"],
                    "taskKind": "code_review",
                    "limit": 5
                }
            }
        }))
        .expect("search response");

    assert_eq!(search["result"]["isError"], false);
    let skills = search["result"]["structuredContent"]["skills"]
        .as_array()
        .expect("skills array");
    assert_eq!(skills.len(), 5);
    let ids: Vec<&str> = skills.iter().filter_map(|s| s["id"].as_str()).collect();
    assert!(ids.contains(&"android-code-review"), "{ids:?}");
    assert!(ids.contains(&"code-review"), "{ids:?}");

    let top_uri = skills[0]["uri"].as_str().expect("uri");
    let top_digest = skills[0]["digest"].as_str().expect("digest");
    assert!(skills[0]["pinnedRef"].as_str().expect("pinnedRef").contains("@sha256:"));

    let fetched = wire
        .dispatch_request(&json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "skills_get",
                "arguments": {
                    "uri": top_uri,
                    "expectedDigest": top_digest
                }
            }
        }))
        .expect("skills_get response");
    assert_eq!(fetched["result"]["isError"], false);

    let read = wire
        .dispatch_request(&json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "resources/read",
            "params": { "uri": top_uri }
        }))
        .expect("resources/read response");
    assert!(read["result"]["contents"][0]["text"].is_string());

    let receipts = wire.invocation_receipts();
    assert!(receipts
        .iter()
        .any(|r| r.kind == "discovery" && r.method == "tools/call:search_skills"));
    assert!(receipts
        .iter()
        .any(|r| r.kind == "load" && r.method == "tools/call:skills_get" && r.uri.as_deref() == Some(top_uri)));
    assert!(receipts
        .iter()
        .any(|r| r.kind == "load" && r.method == "resources/read" && r.uri.as_deref() == Some(top_uri)));

    let raw_log = fs::read_to_string(&log_path).expect("receipt log written");
    let lines: Vec<Value> = raw_log
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).expect("jsonl"))
        .collect();
    assert_eq!(lines.len(), receipts.len());
    assert!(lines.iter().all(|l| l["sha256"].is_string() && l["timestamp"].is_string() && l["kind"].is_string()));
}

#[test]
fn mcp_search_skills_rejects_invalid_arguments_fail_closed() {
    let wire = SkillsWireState::from_embedded(None).expect("wire");
    let bad_calls = [
        json!({"unknown": 1}),
        json!({"query": 123}),
        json!({"stacks": "rust"}),
        json!({"stacks": [42]}),
        json!({"taskKind": "invalid_kind"}),
        json!({"limit": 0}),
        json!({"limit": 99}),
    ];
    for (idx, arguments) in bad_calls.into_iter().enumerate() {
        let resp = wire
            .dispatch_request(&json!({
                "jsonrpc": "2.0",
                "id": idx + 1,
                "method": "tools/call",
                "params": { "name": "search_skills", "arguments": arguments }
            }))
            .expect("error response");
        assert_eq!(resp["error"]["code"], -32602, "case {idx}: {resp}");
    }
}

#[test]
fn cli_resolve_and_verify_work_offline_on_real_git_workspace() {
    let ws = TempDir::new("cli-resolve-verify");
    ws.write(
        "app/build.gradle.kts",
        "plugins { id(\"com.android.application\") }\nandroid { buildFeatures { compose = true } }\n",
    );
    ws.write("app/src/main/AndroidManifest.xml", "<manifest />");
    ws.write("app/src/main/Main.kt", "fun main() { println(\"ok\") }\n");
    ws.git(&["init"]);
    ws.git(&["add", "."]);
    ws.git(&["commit", "-m", "initial"]);

    let resolve_out = Command::new(desk_skills_bin())
        .args([
            "resolve",
            "--workspace",
            ws.root.to_str().expect("utf8"),
            "--task",
            "coding",
            "--json",
        ])
        .stdin(Stdio::null())
        .output()
        .expect("run resolve");
    assert!(
        resolve_out.status.success(),
        "{}",
        String::from_utf8_lossy(&resolve_out.stderr)
    );
    let resolved: Value = serde_json::from_slice(&resolve_out.stdout).expect("resolve json");
    let skills = resolved["skills"].as_array().expect("skills");
    assert!(!skills.is_empty());
    let first_pin = skills[0]["pinnedRef"].as_str().expect("pinnedRef");
    assert!(first_pin.contains("@sha256:"));

    ws.write(
        "app/src/main/Main.kt",
        "fun main() { GlobalScope.launch { println(\"bad\") } }\n",
    );
    let blocked_out = Command::new(desk_skills_bin())
        .args([
            "verify",
            "--workspace",
            ws.root.to_str().expect("utf8"),
            "--task",
            "coding",
            "--loaded-receipt",
            first_pin,
            "--json",
        ])
        .stdin(Stdio::null())
        .output()
        .expect("run verify blocked");
    assert_eq!(blocked_out.status.code(), Some(1));
    let blocked: Value = serde_json::from_slice(&blocked_out.stdout).expect("blocked json");
    assert_eq!(blocked["verdict"], "blocked");
    assert_eq!(blocked["exitCode"], 1);

    ws.write("app/src/main/Main.kt", "fun main() { println(\"clean\") }\n");
    ws.write(
        "app/src/test/MainTest.kt",
        "@Test\nfun works() { assert(true) }\n",
    );
    ws.git(&["add", "app/src/test/MainTest.kt"]);

    let verified_out = Command::new(desk_skills_bin())
        .args([
            "verify",
            "--workspace",
            ws.root.to_str().expect("utf8"),
            "--task",
            "coding",
            "--loaded-receipt",
            first_pin,
            "--require-receipt",
            "--require-tests",
            "--json",
        ])
        .stdin(Stdio::null())
        .output()
        .expect("run verify clean");
    assert!(
        verified_out.status.success(),
        "{}",
        String::from_utf8_lossy(&verified_out.stdout)
    );
    let verified: Value = serde_json::from_slice(&verified_out.stdout).expect("verified json");
    assert_eq!(verified["verdict"], "advisory_only");
    assert_eq!(verified["exitCode"], 0);
    assert_eq!(verified["loadedReceipt"].as_array().expect("receipts").len(), 1);

    let no_receipt_out = Command::new(desk_skills_bin())
        .args([
            "verify",
            "--workspace",
            ws.root.to_str().expect("utf8"),
            "--task",
            "coding",
            "--json",
        ])
        .stdin(Stdio::null())
        .output()
        .expect("run verify no receipt");
    assert!(no_receipt_out.status.success());
    let no_receipt: Value = serde_json::from_slice(&no_receipt_out.stdout).expect("json");
    assert_eq!(no_receipt["verdict"], "advisory_only");

    let bad_usage = Command::new(desk_skills_bin())
        .args(["resolve", "--workspace", ws.root.to_str().expect("utf8"), "--task", "bogus"])
        .stdin(Stdio::null())
        .output()
        .expect("bad usage");
    assert_eq!(bad_usage.status.code(), Some(2));

    let pwn_target = ws.root.join("pwned.txt");
    let bad_base = Command::new(desk_skills_bin())
        .args([
            "verify",
            "--workspace",
            ws.root.to_str().expect("utf8"),
            "--base",
            &format!("--output={}", pwn_target.display()),
            "--json",
        ])
        .stdin(Stdio::null())
        .output()
        .expect("bad base flag");
    assert_eq!(bad_base.status.code(), Some(2));
    assert!(!pwn_target.exists(), "flag injection must never write files");
}

#[test]
fn discovery_receipts_do_not_satisfy_verify_while_mcp_load_receipts_match_host_tree_digest() {
    let ws = TempDir::new("mcp-to-verify-parity");
    ws.write(
        "app/build.gradle.kts",
        "plugins { id(\"com.android.application\") }\nandroid { buildFeatures { compose = true } }\n",
    );
    ws.write("app/src/main/AndroidManifest.xml", "<manifest />");
    ws.write("app/src/main/Main.kt", "fun main() {}\n");
    ws.git(&["init"]);
    ws.git(&["add", "."]);
    ws.git(&["commit", "-m", "init"]);
    ws.write("app/src/main/Main.kt", "fun main() { println(\"ok\") }\n");
    ws.write("app/src/test/MainTest.kt", "@Test\nfun ok() {}\n");

    let log_path = ws.root.join("mcp-receipts.jsonl");
    let wire = SkillsWireState::from_embedded(None)
        .expect("wire")
        .with_receipt_log(log_path.clone());

    let search = wire
        .dispatch_request(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "search_skills",
                "arguments": { "stacks": ["kotlin", "android", "compose"], "taskKind": "coding", "limit": 3 }
            }
        }))
        .expect("search");
    let top_uri = search["result"]["structuredContent"]["skills"][0]["uri"]
        .as_str()
        .expect("uri")
        .to_string();

    let discovery_only = Command::new(desk_skills_bin())
        .args([
            "verify",
            "--workspace",
            ws.root.to_str().expect("utf8"),
            "--task",
            "coding",
            "--receipt-log",
            log_path.to_str().expect("utf8"),
            "--require-receipt",
            "--require-tests",
            "--json",
        ])
        .stdin(Stdio::null())
        .output()
        .expect("verify discovery only");
    assert_eq!(discovery_only.status.code(), Some(1));
    let discovery_json: Value = serde_json::from_slice(&discovery_only.stdout).expect("json");
    assert_eq!(discovery_json["verdict"], "blocked");

    let _ = wire
        .dispatch_request(&json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": { "name": "skills_get", "arguments": { "uri": top_uri } }
        }))
        .expect("skills_get");

    let after_load = Command::new(desk_skills_bin())
        .args([
            "verify",
            "--workspace",
            ws.root.to_str().expect("utf8"),
            "--task",
            "coding",
            "--receipt-log",
            log_path.to_str().expect("utf8"),
            "--require-receipt",
            "--require-tests",
            "--json",
        ])
        .stdin(Stdio::null())
        .output()
        .expect("verify after load");
    assert!(
        after_load.status.success(),
        "{}",
        String::from_utf8_lossy(&after_load.stdout)
    );
    let after_json: Value = serde_json::from_slice(&after_load.stdout).expect("json");
    assert_eq!(after_json["verdict"], "advisory_only");
}

#[cfg(unix)]
#[test]
fn receipt_log_refuses_symlinked_target_and_symlinked_ancestor() {
    use std::os::unix::fs::symlink;

    let ws = TempDir::new("symlink-receipt-log");
    let outside = ws.root.join("outside.txt");
    fs::write(&outside, "untouched").expect("outside");

    let linked_file = ws.root.join("linked.jsonl");
    symlink(&outside, &linked_file).expect("symlink file");
    let wire_file = SkillsWireState::from_embedded(None)
        .expect("wire")
        .with_receipt_log(linked_file.clone());
    let _ = wire_file.dispatch_request(&json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": { "name": "skills_get", "arguments": { "id": "qa-summary" } }
    }));
    assert!(wire_file.last_receipt_write_error().is_some());
    assert_eq!(fs::read_to_string(&outside).unwrap(), "untouched");

    let real_dir = ws.root.join("real_dir");
    fs::create_dir_all(&real_dir).expect("real_dir");
    let linked_dir = ws.root.join("linked_dir");
    symlink(&real_dir, &linked_dir).expect("symlink dir");
    let wire_dir = SkillsWireState::from_embedded(None)
        .expect("wire")
        .with_receipt_log(linked_dir.join("sub/receipts.jsonl"));
    let _ = wire_dir.dispatch_request(&json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/call",
        "params": { "name": "skills_get", "arguments": { "id": "qa-summary" } }
    }));
    assert!(wire_dir.last_receipt_write_error().is_some());
    assert!(!real_dir.join("sub").exists());
}

#[test]
fn legacy_search_skills_receipts_skip_cleanly_and_store_mode_emits_canonical_tree_digest() {
    let ws = TempDir::new("legacy-kind-and-store-digest");
    ws.write("Cargo.toml", "[package]\nname = \"demo\"\n");
    ws.write("src/lib.rs", "pub fn ok() -> i32 { 1 }\n");
    ws.git(&["init"]);
    ws.git(&["add", "."]);
    ws.git(&["commit", "-m", "init"]);
    ws.write("src/lib.rs", "pub fn ok() -> i32 { 2 }\n");
    ws.write("tests/ok_test.rs", "#[test]\nfn ok_works() { assert_eq!(2, 2); }\n");

    let resolve_out = Command::new(desk_skills_bin())
        .args([
            "resolve",
            "--workspace",
            ws.root.to_str().expect("utf8"),
            "--task",
            "coding",
            "--json",
        ])
        .stdin(Stdio::null())
        .output()
        .expect("resolve");
    assert!(resolve_out.status.success());
    let resolved: Value = serde_json::from_slice(&resolve_out.stdout).expect("json");
    let first_skill = &resolved["skills"][0];
    let slug = first_skill["id"].as_str().expect("id");
    let digest = first_skill["sha256"].as_str().expect("sha256");

    let legacy_log = ws.root.join("legacy-receipts.jsonl");
    let legacy_lines = format!(
        "{}\n{}\n{}\n",
        json!({
            "method": "search_skills",
            "slug": slug,
            "sha256": format!("sha256:{digest}"),
            "timestamp": "2026-01-01T00:00:00Z"
        }),
        json!({
            "method": "tools/call:search_skills",
            "slug": slug,
            "sha256": format!("sha256:{digest}"),
            "timestamp": "2026-01-01T00:00:01Z"
        }),
        json!({
            "method": "tools/call:skills_get",
            "slug": slug,
            "sha256": format!("sha256:{digest}"),
            "timestamp": "2026-01-01T00:00:02Z"
        })
    );
    fs::write(&legacy_log, legacy_lines).expect("write legacy log");

    let verify_legacy = Command::new(desk_skills_bin())
        .args([
            "verify",
            "--workspace",
            ws.root.to_str().expect("utf8"),
            "--task",
            "coding",
            "--receipt-log",
            legacy_log.to_str().expect("utf8"),
            "--require-receipt",
            "--require-tests",
            "--json",
        ])
        .stdin(Stdio::null())
        .output()
        .expect("verify legacy log");
    assert!(
        verify_legacy.status.success(),
        "Legacy search_skills lines without kind must be skipped cleanly: {}",
        String::from_utf8_lossy(&verify_legacy.stdout)
    );
    let legacy_json: Value = serde_json::from_slice(&verify_legacy.stdout).expect("json");
    assert_eq!(legacy_json["verdict"], "advisory_only");
    assert_eq!(
        legacy_json["loadedReceipt"].as_array().expect("receipts").len(),
        1
    );

    let store_dir = ws.root.join("skill-store");
    let src_dir = ws.root.join("skill-src/demo-skill");
    fs::create_dir_all(src_dir.join("references")).expect("mkdir");
    let skill_md = b"---\nname: demo-skill\ndescription: Demo store skill\n---\n# Demo\nBody\n";
    let ref_md = b"# Reference\nExtra file\n";
    fs::write(src_dir.join("SKILL.md"), skill_md).expect("write SKILL.md");
    fs::write(src_dir.join("references/guide.md"), ref_md).expect("write ref");

    let import_out = Command::new(desk_skills_bin())
        .args([
            "release",
            "add",
            "--store",
            store_dir.to_str().expect("utf8"),
            "--from",
            src_dir.to_str().expect("utf8"),
            "--version",
            "1.0.0",
        ])
        .stdin(Stdio::null())
        .output()
        .expect("release add");
    assert!(
        import_out.status.success(),
        "release add failed: {}",
        String::from_utf8_lossy(&import_out.stderr)
    );
    let activate_out = Command::new(desk_skills_bin())
        .args([
            "channel",
            "set",
            "--store",
            store_dir.to_str().expect("utf8"),
            "--channel",
            "stable",
            "--skill",
            "demo-skill",
            "--version",
            "1.0.0",
            "--expect-revision",
            "0",
        ])
        .stdin(Stdio::null())
        .output()
        .expect("channel set");
    assert!(
        activate_out.status.success(),
        "channel set failed: {}",
        String::from_utf8_lossy(&activate_out.stderr)
    );

    let expected_tree_digest = format!(
        "sha256:{}",
        compute_desk_tree_v1(&[
            (
                "SKILL.md".to_string(),
                skill_md.len() as u64,
                sha256_lower_hex(skill_md),
            ),
            (
                "references/guide.md".to_string(),
                ref_md.len() as u64,
                sha256_lower_hex(ref_md),
            ),
        ])
    );
    let skill_md_digest = format!("sha256:{}", sha256_lower_hex(skill_md));
    assert_ne!(expected_tree_digest, skill_md_digest);

    let source = StoreSource::open(&store_dir, "stable", None).expect("open store");
    let snapshot = source.snapshot().expect("snapshot");
    let catalog = snapshot.legacy_catalog();
    let entry = catalog.entries()[0];
    assert_eq!(entry.tree_digest, expected_tree_digest);

    let wire = SkillsWireState::from_store(
        &store_dir,
        "stable",
        None,
        ProtocolMode::compile_default(),
    )
    .expect("store wire");
    let _ = wire
        .dispatch_request(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": "skills_get", "arguments": { "id": "demo-skill" } }
        }))
        .expect("store skills_get");
    let receipts = wire.invocation_receipts();
    assert_eq!(receipts.len(), 1);
    assert_eq!(receipts[0].sha256.as_deref(), Some(expected_tree_digest.as_str()));
}

#[test]
fn mcp_exposes_readonly_coding_and_review_principles_for_coding_and_review_only() {
    let wire = SkillsWireState::from_embedded(None).expect("wire");

    let fetched = wire
        .dispatch_request(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "skills_get",
                "arguments": { "id": "coding-and-review-principles" }
            }
        }))
        .expect("skills_get");
    assert_eq!(fetched["result"]["isError"], false);
    assert_eq!(
        fetched["result"]["structuredContent"]["skill"]["id"],
        "coding-and-review-principles"
    );
    let body_text = fetched["result"]["structuredContent"]["skill"]["files"][0]["text"]
        .as_str()
        .expect("skill text");
    assert!(body_text.contains("Single Responsibility Principle (SRP)"));
    assert!(body_text.contains("Measured UI layout verification"));

    for task_kind in ["coding", "code_review"] {
        let search = wire
            .dispatch_request(&json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {
                    "name": "search_skills",
                    "arguments": { "taskKind": task_kind, "limit": 1 }
                }
            }))
            .expect("search");
        assert_eq!(search["result"]["isError"], false);
        let skills = search["result"]["structuredContent"]["skills"]
            .as_array()
            .expect("skills");
        assert_eq!(skills.len(), 1, "taskKind={task_kind}");
        assert_eq!(
            skills[0]["id"], "coding-and-review-principles",
            "taskKind={task_kind}"
        );
    }

    let general_search = wire
        .dispatch_request(&json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "search_skills",
                "arguments": {
                    "taskKind": "general",
                    "query": "coding-and-review-principles srp checklist",
                    "limit": 6
                }
            }
        }))
        .expect("general search");
    assert_eq!(general_search["result"]["isError"], false);
    let general_skills = general_search["result"]["structuredContent"]["skills"]
        .as_array()
        .expect("general skills");
    assert!(
        !general_skills
            .iter()
            .any(|s| s["id"] == "coding-and-review-principles"),
        "General search must not auto-return coding-and-review-principles"
    );
}

#[test]
fn mcp_exposes_readonly_multi_platform_ui_design_with_receipts_and_no_backend_pollution() {
    let wire = SkillsWireState::from_embedded(None).expect("wire");

    let list = wire
        .dispatch_request(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "skills_list",
                "arguments": {}
            }
        }))
        .expect("skills_list");
    assert_eq!(list["result"]["isError"], false);
    let listed = list["result"]["structuredContent"]["skills"]
        .as_array()
        .expect("listed skills");
    assert!(
        listed.iter().any(|s| s["id"] == "multi-platform-ui-design"),
        "multi-platform-ui-design must be listed via MCP skills_list"
    );

    let fetched = wire
        .dispatch_request(&json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": "skills_get",
                "arguments": { "id": "multi-platform-ui-design" }
            }
        }))
        .expect("skills_get");
    assert_eq!(fetched["result"]["isError"], false);
    let skill_obj = &fetched["result"]["structuredContent"]["skill"];
    assert_eq!(skill_obj["id"], "multi-platform-ui-design");
    let files = skill_obj["files"].as_array().expect("skill files");
    assert!(
        files
            .iter()
            .any(|f| f["relPath"] == "references/platform-token-mapping.md"),
        "skills_get must expose platform-token-mapping.md reference"
    );
    let skill_text = files
        .iter()
        .find(|f| f["relPath"] == "SKILL.md")
        .and_then(|f| f["text"].as_str())
        .expect("SKILL.md text");
    assert!(skill_text.contains("1280×800"));
    assert!(skill_text.contains("412×915"));
    assert!(skill_text.contains("393×852"));
    assert!(skill_text.contains("390×844"));

    let ui_search = wire
        .dispatch_request(&json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "search_skills",
                "arguments": {
                    "taskKind": "general",
                    "query": "UI 디자인 시스템 컴포즈 스위프트UI",
                    "limit": 5
                }
            }
        }))
        .expect("ui search");
    assert_eq!(ui_search["result"]["isError"], false);
    let ui_skills = ui_search["result"]["structuredContent"]["skills"]
        .as_array()
        .expect("ui skills");
    let ui_hit = ui_skills
        .iter()
        .find(|s| s["id"] == "multi-platform-ui-design")
        .expect("multi-platform-ui-design must match UI design query");
    assert!(
        ui_hit["pinnedRef"]
            .as_str()
            .is_some_and(|p| p.starts_with("multi-platform-ui-design@sha256:"))
    );

    for (req_id, bad_query) in [
        (4, "postgresql index migration sql backend api"),
        (5, "database schema design"),
        (6, "docker compose postgres"),
        (7, "multi-tenant backend"),
        (8, "cross-platform build"),
        (9, "API design"),
        (10, "API 디자인"),
        (11, "DB 스키마 디자인"),
    ] {
        let backend_search = wire
            .dispatch_request(&json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "method": "tools/call",
                "params": {
                    "name": "search_skills",
                    "arguments": {
                        "taskKind": "general",
                        "query": bad_query,
                        "limit": 6
                    }
                }
            }))
            .expect("backend search");
        assert_eq!(backend_search["result"]["isError"], false);
        let backend_skills = backend_search["result"]["structuredContent"]["skills"]
            .as_array()
            .expect("backend skills");
        assert!(
            !backend_skills
                .iter()
                .any(|s| s["id"] == "multi-platform-ui-design"),
            "Non-UI search '{bad_query}' must not return multi-platform-ui-design"
        );
    }

    let receipts = wire.invocation_receipts();
    assert!(
        receipts
            .iter()
            .any(|r| r.kind == "load" && r.method == "tools/call:skills_get" && r.sha256.is_some()),
        "skills_get must record immutable sha256 load receipt"
    );
}

#[test]
fn writing_skills_distinguish_manuscripts_from_work_prose_in_korean() {
    let wire = SkillsWireState::from_embedded(None).expect("wire");
    for (query, expected) in [
        ("에세이를 다듬어 줘", Some("edit-manuscript")),
        ("소설을 써 줘", Some("edit-manuscript")),
        ("회고록 퇴고", Some("edit-manuscript")),
        ("사업 보고서 작성", Some("write-for-work")),
        ("메일 초안", Some("write-for-work")),
        ("테이블 칼럼 추가", None),
        ("Rust compile error", None),
    ] {
        let response = wire.dispatch_request(&json!({
            "jsonrpc":"2.0", "id":1, "method":"tools/call",
            "params":{"name":"search_skills","arguments":{"query":query,"taskKind":"general","limit":6}}
        })).expect("search");
        let rows = response["result"]["structuredContent"]["skills"]
            .as_array()
            .unwrap();
        for name in ["edit-manuscript", "write-for-work"] {
            assert_eq!(
                rows.iter().any(|row| row["id"] == name),
                expected == Some(name),
                "{query}: {name}"
            );
        }
    }
}

#[test]
fn database_design_skill_is_published_in_mcp_and_matches_db_queries_without_ui_cross_trigger() {
    let wire = SkillsWireState::from_embedded(None).expect("wire");

    let fetched = wire
        .dispatch_request(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "skills_get",
                "arguments": { "id": "database-design" }
            }
        }))
        .expect("skills_get database-design");
    assert_eq!(fetched["result"]["isError"], false);
    assert_eq!(
        fetched["result"]["structuredContent"]["skill"]["id"],
        "database-design"
    );
    let body_text = fetched["result"]["structuredContent"]["skill"]["files"][0]["text"]
        .as_str()
        .expect("database-design text");
    assert!(body_text.contains("PostgreSQL"));
    assert!(body_text.contains("Redis"));

    for (req_id, query) in [
        (2, "database schema design and indexing"),
        (3, "PostgreSQL transaction isolation deadlock"),
        (4, "DB 스키마 설계 및 마이그레이션"),
    ] {
        let search = wire
            .dispatch_request(&json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "method": "tools/call",
                "params": {
                    "name": "search_skills",
                    "arguments": {
                        "taskKind": "general",
                        "query": query,
                        "limit": 6
                    }
                }
            }))
            .expect("db search");
        assert_eq!(search["result"]["isError"], false);
        let skills = search["result"]["structuredContent"]["skills"]
            .as_array()
            .expect("skills");
        assert!(
            skills.iter().any(|s| s["id"] == "database-design"),
            "Expected database-design for query '{query}', got {skills:?}"
        );
    }

    for (req_id, bad_query) in [
        (5, "UI design system tokens"),
        (6, "React layout animation"),
        (7, "Explain React hooks"),
        (8, "Fix index.ts"),
        (9, "Update Cargo.lock"),
        (10, "HTTP browser cache"),
        (11, "이미지 캐시 추가"),
        (12, "배열 인덱스 버그"),
        (13, "샌드박스 격리"),
        (14, "zod schema"),
        (15, "JSON schema"),
        (16, "GraphQL 스키마"),
    ] {
        let search = wire
            .dispatch_request(&json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "method": "tools/call",
                "params": {
                    "name": "search_skills",
                    "arguments": {
                        "taskKind": "general",
                        "query": bad_query,
                        "limit": 6
                    }
                }
            }))
            .expect("ui search");
        assert_eq!(search["result"]["isError"], false);
        let skills = search["result"]["structuredContent"]["skills"]
            .as_array()
            .expect("skills");
        assert!(
            !skills.iter().any(|s| s["id"] == "database-design"),
            "Non-DB search '{bad_query}' must not return database-design"
        );
    }
}
