use std::fs;

use serde_json::{Value, json};

use crate::support::{
    CHANNEL, Rpc, StdioServer, TestDir, activate, cli, overwrite, path_str, publish, stderr_text,
    stdout_json,
};

fn tool(server: &mut StdioServer, name: &str, arguments: Value) -> Value {
    server.result("tools/call", json!({"name": name, "arguments": arguments}))["structuredContent"]
        .clone()
}

#[test]
fn standard_manifest_is_closed_and_the_verified_file_retains_custom_frontmatter() {
    let dir = TestDir::new("custom-frontmatter");
    let markdown = "---\nname: demo\ndescription: Custom manifest\nmetadata:\n  origin: fixture\n  custom:\n    nested: value\n---\nBody\n";
    publish(
        &dir,
        "demo",
        "1.0.0",
        "",
        &[("SKILL.md", markdown.as_bytes())],
    );
    activate(&dir, "demo", "1.0.0", 0);
    let mut server = StdioServer::start(&dir, &[]);
    let listed = tool(&mut server, "skills_list", json!({}));
    let got = tool(&mut server, "skills_get", json!({"id":"demo"}));
    let manifest = json!({"name":"demo","description":"Custom manifest","license":null,
                          "metadata":{"author":null,"version":null,"origin":"fixture"}});
    assert_eq!(listed["skills"][0]["manifest"], manifest);
    assert_eq!(got["skill"]["manifest"], manifest);
    assert_eq!(got["skill"]["files"][0]["text"], markdown);
}

#[test]
fn standard_tools_prompts_and_legacy_uris_follow_the_active_versions() {
    let dir = TestDir::new("legacy");
    publish(
        &dir,
        "demo",
        "1.0.0",
        "first body",
        &[("references/a.md", b"a")],
    );
    publish(&dir, "demo", "2.0.0", "second body", &[]);
    activate(&dir, "demo", "1.0.0", 0);
    let mut server = StdioServer::start(&dir, &[]);

    let listed = tool(&mut server, "skills_list", json!({}));
    assert_eq!(listed["skills"].as_array().expect("skills").len(), 1);
    assert_eq!(listed["skills"][0]["version"], "1.0.0");
    assert_eq!(
        listed["skills"][0]["uri"],
        "skill://desk/demo/1.0.0/SKILL.md"
    );

    let got = tool(&mut server, "skills_get", json!({"id": "demo"}));
    assert!(
        got["skill"]["files"][0]["text"]
            .as_str()
            .expect("text")
            .contains("first body")
    );

    let legacy = server.read("skill://desk/demo/1.0.0/SKILL.md");
    assert!(
        legacy["text"]
            .as_str()
            .expect("text")
            .contains("first body")
    );
    let prompt = server.result("prompts/get", json!({"name": "demo"}));
    assert!(
        prompt["messages"][0]["content"]["text"]
            .as_str()
            .expect("prompt text")
            .contains("first body")
    );

    activate(&dir, "demo", "2.0.0", 1);
    let got = tool(&mut server, "skills_get", json!({"id": "demo"}));
    assert!(
        got["skill"]["files"][0]["text"]
            .as_str()
            .expect("text")
            .contains("second body")
    );
    assert_eq!(
        server.error_code(
            "resources/read",
            json!({"uri": "skill://desk/demo/1.0.0/SKILL.md"})
        ),
        -32602
    );
    assert_eq!(
        server.error_code(
            "tools/call",
            json!({"name": "skills_get", "arguments": {"id": "demo", "version": "1.0.0"}})
        ),
        -32602
    );
}

#[test]
fn tampered_active_release_disappears_from_standard_tools_and_errors_on_get() {
    let dir = TestDir::new("legacy-tamper");
    publish(
        &dir,
        "alpha",
        "1.0.0",
        "alpha body",
        &[("references/a.md", b"abcd")],
    );
    publish(&dir, "beta", "1.0.0", "beta body", &[]);
    activate(&dir, "alpha", "1.0.0", 0);
    activate(&dir, "beta", "1.0.0", 1);
    let mut server = StdioServer::start(&dir, &[]);
    assert_eq!(
        tool(&mut server, "skills_list", json!({}))["skills"]
            .as_array()
            .expect("skills")
            .len(),
        2
    );

    overwrite(
        dir.store()
            .join("releases/alpha/1.0.0/files/references/a.md"),
        b"abce",
    )
    .expect("tamper");
    let listed = tool(&mut server, "skills_list", json!({}));
    let names: Vec<&str> = listed["skills"]
        .as_array()
        .expect("skills")
        .iter()
        .map(|s| s["name"].as_str().expect("name"))
        .collect();
    assert_eq!(names, ["beta"]);
    assert_eq!(
        server.error_code(
            "tools/call",
            json!({"name": "skills_get", "arguments": {"id": "alpha"}})
        ),
        -32602
    );
}

#[test]
fn an_empty_or_unwritten_channel_serves_nothing_and_a_corrupt_one_is_an_internal_error() {
    let dir = TestDir::new("empty-channel");
    publish(&dir, "demo", "1.0.0", "body", &[]);
    let mut server = StdioServer::start(&dir, &[]);
    let listed = tool(&mut server, "skills_list", json!({}));
    assert_eq!(listed["skills"], json!([]));

    fs::create_dir_all(dir.store().join("channels")).expect("channels");
    let channel_file = dir.store().join("channels").join(format!("{CHANNEL}.json"));
    overwrite(&channel_file, "{ not json").expect("corrupt");
    assert_eq!(
        server.error_code(
            "tools/call",
            json!({"name": "skills_list", "arguments": {}})
        ),
        -32603
    );
    server.result("ping", json!({}));
    server.result("tools/list", json!({}));

    fs::remove_file(&channel_file).expect("remove");
    activate(&dir, "demo", "1.0.0", 0);
    assert_eq!(
        tool(&mut server, "skills_list", json!({}))["skills"][0]["name"],
        "demo"
    );
}

#[test]
fn startup_and_config_validation_for_store_mode() {
    let dir = TestDir::new("startup");
    let missing = dir.path().join("does-not-exist");
    let out = cli(&["--store", path_str(&missing), "--channel", CHANNEL]);
    assert_eq!(out.status.code(), Some(1));
    assert!(
        stderr_text(&out).contains("store_unavailable"),
        "{}",
        stderr_text(&out)
    );

    let store = dir.store();
    fs::create_dir_all(&store).expect("store dir");
    let bad_channel = cli(&["--store", path_str(&store), "--channel", "Not Valid"]);
    assert_eq!(bad_channel.status.code(), Some(1));

    let only_store = cli(&["--store", path_str(&store)]);
    assert_eq!(only_store.status.code(), Some(2));
    let only_channel = cli(&["--channel", CHANNEL]);
    assert_eq!(only_channel.status.code(), Some(2));

    let config = stdout_json(&cli(&[
        "--store",
        path_str(&store),
        "--channel",
        CHANNEL,
        "--print-config",
        "claude",
    ]));
    let args = config["mcpServers"]["desk-skills"]["args"]
        .as_array()
        .expect("args");
    assert!(
        args.windows(2)
            .any(|w| w[0] == "--store" && w[1] == path_str(&store))
    );
    assert!(
        args.windows(2)
            .any(|w| w[0] == "--channel" && w[1] == CHANNEL)
    );
}

#[test]
fn store_mode_is_read_only_for_the_server_process() {
    let dir = TestDir::new("readonly");
    publish(&dir, "demo", "1.0.0", "body", &[]);
    activate(&dir, "demo", "1.0.0", 0);
    let before = crate::support::tree_snapshot(&dir.store());
    let mut server = StdioServer::start(&dir, &[]);
    let _ = tool(&mut server, "skills_list", json!({}));
    let _ = server.call(
        "resources/read",
        json!({"uri": "skill://desk/demo/1.0.0/SKILL.md"}),
    );
    assert_eq!(crate::support::tree_snapshot(&dir.store()), before);
}

#[test]
fn an_excluded_active_release_is_reported_once_on_stderr_without_file_contents() {
    let dir = TestDir::new("exclusion-log");
    let secret: &[u8] = b"classified reference body";
    publish(
        &dir,
        "alpha",
        "1.0.0",
        "alpha",
        &[("references/a.md", secret)],
    );
    publish(&dir, "beta", "1.0.0", "beta", &[]);
    activate(&dir, "alpha", "1.0.0", 0);
    activate(&dir, "beta", "1.0.0", 1);
    let mut server = StdioServer::start(&dir, &[]);
    let target = dir
        .store()
        .join("releases/alpha/1.0.0/files/references/a.md");

    let _ = tool(&mut server, "skills_list", json!({}));
    overwrite(&target, b"tampered body......!!!!").expect("tamper");
    for _ in 0..3 {
        let _ = tool(&mut server, "skills_list", json!({}));
    }
    overwrite(&target, secret).expect("restore");
    let _ = tool(&mut server, "skills_list", json!({}));
    overwrite(&target, b"tampered again....!!!!").expect("tamper again");
    let _ = tool(&mut server, "skills_list", json!({}));

    let log = server.finish_and_collect_stderr();
    let lines: Vec<&str> = log.lines().collect();
    assert_eq!(
        lines,
        [
            "release alpha@1.0.0 excluded: integrity_mismatch",
            "release alpha@1.0.0 excluded: integrity_mismatch"
        ],
        "one line per exclusion episode, none for healthy releases"
    );
    assert!(!log.contains("tampered") && !log.contains("classified"));
}

#[test]
fn page_size_applies_to_store_sources_and_uris_surface_store_errors() {
    use af_skills_mcp::wire::{ProtocolMode, SkillsWireState};

    let dir = TestDir::new("page-size");
    for (index, name) in ["aa", "bb", "cc"].into_iter().enumerate() {
        publish(&dir, name, "1.0.0", name, &[]);
        activate(&dir, name, "1.0.0", index as u64);
    }
    let wire =
        SkillsWireState::from_store(&dir.store(), CHANNEL, None, ProtocolMode::compile_default())
            .expect("wire")
            .with_page_size(2);
    let call = |method: &str, params: Value| {
        wire.dispatch_request(&json!({"jsonrpc":"2.0","id":1,"method":method,"params":params}))
            .expect("response")
    };
    let first = call(
        "tools/call",
        json!({"name": "skills_list", "arguments": {}}),
    );
    let page = &first["result"]["structuredContent"];
    assert_eq!(page["skills"].as_array().expect("skills").len(), 2);
    assert_eq!(page["nextCursor"], "2");
    assert_eq!(wire.uris().expect("uris").len(), 3);

    let channel_file = dir.store().join("channels").join(format!("{CHANNEL}.json"));
    overwrite(&channel_file, "{ not json").expect("corrupt");
    let err = wire
        .uris()
        .expect_err("uris must not hide a broken channel");
    assert_eq!(err.0, -32603);
}
