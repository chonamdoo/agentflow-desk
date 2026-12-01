use std::collections::BTreeMap;
use std::fs;

use af_skill_bundle::store::SkillStore;
use serde_json::{Value, json};

use crate::support::{
    CHANNEL, HttpServer, Rpc, StdioServer, TestDir, activate, base64_decode, digest_of, make_skill,
    make_skill_with_md, native_uri, overwrite, publish, release_add, replace_with_binary, skill_md,
};

fn skill_resources(skill: &Value) -> Vec<(&str, &str, u64)> {
    skill["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .map(|r| {
            (
                r["uri"].as_str().expect("uri"),
                r["digest"].as_str().expect("digest"),
                r["size"].as_u64().expect("size"),
            )
        })
        .collect()
}

fn assert_read_matches(server: &mut impl Rpc, uri: &str, expected: &[u8]) {
    let content = server.read(uri);
    let text = content["text"].as_str().expect("text content");
    assert_eq!(text.as_bytes(), expected, "{uri}");
}

#[test]
fn a_draft_release_is_hidden_until_the_channel_points_at_it() {
    let dir = TestDir::new("draft");
    publish(
        &dir,
        "demo",
        "1.0.0",
        "draft body",
        &[("references/a.md", b"a")],
    );
    let mut server = StdioServer::start(&dir, &[]);
    let skill_uri = native_uri("1.0.0", "demo", "SKILL.md");
    let ref_uri = native_uri("1.0.0", "demo", "references/a.md");

    assert!(server.list().is_empty());
    assert_eq!(
        server.result("resources/list", json!({}))["resources"],
        json!([])
    );
    assert_eq!(
        server.error_code("skills/get", json!({"uri": skill_uri})),
        -32602
    );
    assert_eq!(
        server.error_code("resources/read", json!({"uri": skill_uri})),
        -32602
    );
    assert_eq!(
        server.error_code("resources/read", json!({"uri": ref_uri})),
        -32602
    );

    activate(&dir, "demo", "1.0.0", 0);
    assert_eq!(server.list_uris(), std::slice::from_ref(&skill_uri));
    assert_eq!(
        server.result("skills/get", json!({"uri": skill_uri}))["skill"]["uri"],
        skill_uri
    );
    assert_read_matches(&mut server, &ref_uri, b"a");
}

#[test]
fn an_unactivated_second_version_stays_hidden_while_the_first_is_active() {
    let dir = TestDir::new("draft-next");
    publish(&dir, "demo", "1.0.0", "one", &[]);
    publish(&dir, "demo", "2.0.0", "two", &[]);
    activate(&dir, "demo", "1.0.0", 0);
    let mut server = StdioServer::start(&dir, &[]);
    let v2 = native_uri("2.0.0", "demo", "SKILL.md");
    assert_eq!(
        server.list_uris(),
        [native_uri("1.0.0", "demo", "SKILL.md")]
    );
    assert_eq!(
        server.error_code("resources/read", json!({"uri": v2})),
        -32602
    );
    assert_eq!(server.error_code("skills/get", json!({"uri": v2})), -32602);
}

#[test]
fn rollout_and_rollback_serve_one_active_version_while_every_published_uri_keeps_its_bytes() {
    let dir = TestDir::new("rollout");
    let v1_ref: &[u8] = b"reference one\n";
    let v2_ref: &[u8] = b"reference two, longer\n";
    publish(
        &dir,
        "demo",
        "1.0.0",
        "body one",
        &[("references/r.md", v1_ref)],
    );
    publish(
        &dir,
        "demo",
        "2.0.0",
        "body two",
        &[("references/r.md", v2_ref)],
    );
    activate(&dir, "demo", "1.0.0", 0);
    let mut server = StdioServer::start(&dir, &[]);

    let v1_uri = native_uri("1.0.0", "demo", "SKILL.md");
    let v2_uri = native_uri("2.0.0", "demo", "SKILL.md");
    let v1_skill_md = skill_md("demo", "body one").into_bytes();
    let v2_skill_md = skill_md("demo", "body two").into_bytes();

    let first = server.list();
    assert_eq!(first.len(), 1);
    assert_eq!(first[0]["uri"], v1_uri);
    assert_eq!(
        skill_resources(&first[0]),
        [
            (
                v1_uri.as_str(),
                digest_of(&v1_skill_md).as_str(),
                v1_skill_md.len() as u64
            ),
            (
                native_uri("1.0.0", "demo", "references/r.md").as_str(),
                digest_of(v1_ref).as_str(),
                v1_ref.len() as u64
            ),
        ]
    );

    activate(&dir, "demo", "2.0.0", 1);
    let second = server.list();
    assert_eq!(second.len(), 1, "only the active version is listed");
    assert_eq!(second[0]["uri"], v2_uri);
    assert_eq!(skill_resources(&second[0])[1].1, digest_of(v2_ref));

    assert_read_matches(&mut server, &v1_uri, &v1_skill_md);
    assert_read_matches(
        &mut server,
        &native_uri("1.0.0", "demo", "references/r.md"),
        v1_ref,
    );
    assert_read_matches(&mut server, &v2_uri, &v2_skill_md);
    let old_get = server.result("skills/get", json!({"uri": v1_uri}));
    assert_eq!(old_get["skill"]["uri"], v1_uri);
    assert_eq!(
        skill_resources(&old_get["skill"])[0].1,
        digest_of(&v1_skill_md)
    );
    assert_eq!(old_get["resultType"], "complete");

    activate(&dir, "demo", "1.0.0", 2);
    let back = server.list();
    assert_eq!(back.len(), 1);
    assert_eq!(back[0]["uri"], v1_uri);
    assert_eq!(back, first);
    assert_read_matches(&mut server, &v2_uri, &v2_skill_md);
}

#[test]
fn every_skill_name_is_listed_once_at_its_active_version() {
    let dir = TestDir::new("multi");
    publish(&dir, "zeta", "1.0.0", "z", &[]);
    publish(&dir, "alpha", "1.0.0", "a1", &[]);
    publish(&dir, "alpha", "1.1.0", "a2", &[]);
    activate(&dir, "zeta", "1.0.0", 0);
    activate(&dir, "alpha", "1.0.0", 1);
    activate(&dir, "alpha", "1.1.0", 2);
    let mut server = StdioServer::start(&dir, &[]);
    assert_eq!(
        server.list_uris(),
        [
            native_uri("1.1.0", "alpha", "SKILL.md"),
            native_uri("1.0.0", "zeta", "SKILL.md")
        ]
    );
    assert_read_matches(
        &mut server,
        &native_uri("1.0.0", "alpha", "SKILL.md"),
        skill_md("alpha", "a1").as_bytes(),
    );

    let mut only = StdioServer::start(&dir, &["--only", "zeta"]);
    assert_eq!(only.list_uris(), [native_uri("1.0.0", "zeta", "SKILL.md")]);
    assert_eq!(
        only.error_code(
            "resources/read",
            json!({"uri": native_uri("1.1.0", "alpha", "SKILL.md")})
        ),
        -32602
    );
}

#[test]
fn a_multi_file_skill_exposes_every_file_with_matching_digests_and_encodings() {
    let dir = TestDir::new("multifile");
    let binary: Vec<u8> = vec![0x89, b'P', b'N', b'G', 0, 1, 2, 255, 254];
    let json_bytes: &[u8] = b"{\"k\": 1}\n";
    let script: &[u8] = b"#!/bin/sh\necho hi\n";
    let guide: &[u8] = "# Guide\nunicode: \u{d55c}\u{ae00}\n".as_bytes();
    publish(
        &dir,
        "demo",
        "1.0.0",
        "multi",
        &[
            ("references/guide.md", guide),
            ("references/data.json", json_bytes),
            ("scripts/run.sh", script),
            ("assets/logo.png", b"placeholder"),
        ],
    );
    replace_with_binary(&dir, "demo", "1.0.0", "assets/logo.png", &binary);
    activate(&dir, "demo", "1.0.0", 0);
    let mut server = StdioServer::start(&dir, &[]);

    let skill_md_bytes = skill_md("demo", "multi").into_bytes();
    let expected: Vec<(&str, &[u8], &str)> = vec![
        ("SKILL.md", &skill_md_bytes, "text/markdown"),
        ("assets/logo.png", &binary, "application/octet-stream"),
        ("references/data.json", json_bytes, "application/json"),
        ("references/guide.md", guide, "text/markdown"),
        ("scripts/run.sh", script, "text/plain"),
    ];

    let skills = server.list();
    let resources = skill_resources(&skills[0]);
    assert_eq!(resources.len(), expected.len());
    assert_eq!(resources[0].0, native_uri("1.0.0", "demo", "SKILL.md"));
    for ((uri, digest, size), (path, bytes, _)) in resources.iter().zip(&expected) {
        assert_eq!(*uri, native_uri("1.0.0", "demo", path));
        assert_eq!(*digest, digest_of(bytes));
        assert_eq!(*size, bytes.len() as u64);
    }

    let listed = server.result("resources/list", json!({}))["resources"]
        .as_array()
        .expect("resources")
        .clone();
    assert_eq!(listed.len(), expected.len());
    assert_eq!(listed[0]["uri"], native_uri("1.0.0", "demo", "SKILL.md"));
    for (entry, (path, bytes, mime)) in listed.iter().zip(&expected) {
        assert_eq!(entry["uri"], native_uri("1.0.0", "demo", path));
        assert_eq!(entry["mimeType"], *mime);
        assert_eq!(entry["digest"], digest_of(bytes));
        assert_eq!(entry["size"], bytes.len());
    }

    for (path, bytes, mime) in &expected {
        let uri = native_uri("1.0.0", "demo", path);
        let content = server.read(&uri);
        assert_eq!(content["uri"], uri);
        assert_eq!(content["mimeType"], *mime);
        let served = match (content.get("text"), content.get("blob")) {
            (Some(text), None) => text.as_str().expect("text").as_bytes().to_vec(),
            (None, Some(blob)) => base64_decode(blob.as_str().expect("blob")),
            other => panic!("exactly one of text/blob expected: {other:?}"),
        };
        assert_eq!(&served, bytes, "{path}");
        assert_eq!(digest_of(&served), digest_of(bytes));
    }
    let png = server.read(&native_uri("1.0.0", "demo", "assets/logo.png"));
    assert!(png.get("text").is_none() && png["blob"].is_string());

    for unknown in [
        "references/missing.md",
        "references/../SKILL.md",
        "SKILL.md/x",
        "scripts",
    ] {
        let uri = native_uri("1.0.0", "demo", unknown);
        assert_eq!(
            server.error_code("resources/read", json!({"uri": uri})),
            -32602,
            "{unknown}"
        );
    }
}

#[test]
fn tampering_after_publish_errors_on_read_and_drops_only_that_skill_from_the_list() {
    for (label, tamper) in [
        (
            "same-size edit",
            Box::new(|bytes: &[u8]| {
                let mut edited = bytes.to_vec();
                edited[0] ^= 0x01;
                edited
            }) as Box<dyn Fn(&[u8]) -> Vec<u8>>,
        ),
        (
            "truncation",
            Box::new(|bytes: &[u8]| bytes[..bytes.len() - 1].to_vec()),
        ),
        ("extension", Box::new(|bytes: &[u8]| [bytes, b"!"].concat())),
    ] {
        let dir = TestDir::new("tamper");
        let secret: &[u8] = b"sensitive reference text";
        publish(
            &dir,
            "alpha",
            "1.0.0",
            "alpha",
            &[("references/r.md", secret)],
        );
        publish(
            &dir,
            "beta",
            "1.0.0",
            "beta",
            &[("references/r.md", b"beta ref")],
        );
        activate(&dir, "alpha", "1.0.0", 0);
        activate(&dir, "beta", "1.0.0", 1);
        let mut server = StdioServer::start(&dir, &[]);
        assert_eq!(server.list().len(), 2, "{label}");

        let target = dir
            .store()
            .join("releases/alpha/1.0.0/files/references/r.md");
        let edited = tamper(secret);
        overwrite(&target, &edited).expect("tamper");

        let alpha_ref = native_uri("1.0.0", "alpha", "references/r.md");
        let reply = server.call("resources/read", json!({"uri": alpha_ref}));
        assert_eq!(reply["error"]["code"], -32603, "{label}: {reply}");
        assert!(reply.get("result").is_none(), "{label}");
        let message = reply["error"]["message"].as_str().expect("message");
        assert!(
            !message.contains(&String::from_utf8_lossy(&edited).into_owned()),
            "{label}"
        );

        assert_eq!(
            server.list_uris(),
            [native_uri("1.0.0", "beta", "SKILL.md")],
            "{label}"
        );
        assert_eq!(
            server.error_code(
                "skills/get",
                json!({"uri": native_uri("1.0.0", "alpha", "SKILL.md")})
            ),
            -32603,
            "{label}"
        );
        assert_read_matches(
            &mut server,
            &native_uri("1.0.0", "beta", "references/r.md"),
            b"beta ref",
        );
        let listed = server.result("resources/list", json!({}))["resources"]
            .as_array()
            .expect("resources")
            .clone();
        assert!(
            listed
                .iter()
                .all(|r| r["name"].as_str().expect("name").starts_with("beta/")),
            "{label}"
        );

        overwrite(&target, secret).expect("restore");
        assert_eq!(
            server.list().len(),
            2,
            "{label}: restored release is served again"
        );
        assert_read_matches(&mut server, &alpha_ref, secret);
    }
}

#[test]
fn a_tampered_retained_old_version_errors_without_affecting_the_active_one() {
    let dir = TestDir::new("tamper-old");
    publish(
        &dir,
        "demo",
        "1.0.0",
        "one",
        &[("references/r.md", b"old ref")],
    );
    publish(&dir, "demo", "2.0.0", "two", &[]);
    activate(&dir, "demo", "1.0.0", 0);
    activate(&dir, "demo", "2.0.0", 1);
    let mut server = StdioServer::start(&dir, &[]);
    overwrite(
        dir.store()
            .join("releases/demo/1.0.0/files/references/r.md"),
        b"evil ref",
    )
    .expect("tamper");
    assert_eq!(
        server.error_code(
            "resources/read",
            json!({"uri": native_uri("1.0.0", "demo", "references/r.md")})
        ),
        -32603
    );
    assert_eq!(
        server.list_uris(),
        [native_uri("2.0.0", "demo", "SKILL.md")]
    );

    fs::remove_file(dir.store().join("releases/demo/1.0.0/release.json")).expect("remove manifest");
    let old_skill = native_uri("1.0.0", "demo", "SKILL.md");
    assert_eq!(
        server.error_code("resources/read", json!({"uri": old_skill})),
        -32603
    );
    assert_eq!(
        server.error_code("skills/get", json!({"uri": old_skill})),
        -32603
    );
    assert_eq!(
        server.list_uris(),
        [native_uri("2.0.0", "demo", "SKILL.md")]
    );
}

#[test]
fn listings_are_paginated_with_cursors_across_all_active_skills() {
    let dir = TestDir::new("pagination");
    let store = SkillStore::new(dir.store());
    for index in 0..51 {
        let name = format!("skill-{index:02}");
        let src = make_skill(&dir.source_root(), &name, "body", &[]);
        store
            .add_release(&src, "1.0.0", BTreeMap::new())
            .expect("add release");
        store
            .set_channel(CHANNEL, &name, "1.0.0", index)
            .expect("activate");
    }
    let mut server = StdioServer::start(&dir, &[]);

    let first = server.result("skills/list", json!({}));
    assert_eq!(first["skills"].as_array().expect("skills").len(), 50);
    assert_eq!(first["nextCursor"], "50");
    assert_eq!(
        first["skills"][0]["uri"],
        native_uri("1.0.0", "skill-00", "SKILL.md")
    );
    let second = server.result("skills/list", json!({"cursor": "50"}));
    let tail = second["skills"].as_array().expect("skills");
    assert_eq!(tail.len(), 1);
    assert_eq!(tail[0]["uri"], native_uri("1.0.0", "skill-50", "SKILL.md"));
    assert!(second.get("nextCursor").is_none());
    assert_eq!(
        server.error_code("skills/list", json!({"cursor": "52"})),
        -32602
    );
    assert_eq!(
        server.error_code("skills/list", json!({"cursor": "x"})),
        -32602
    );

    let resources = server.result("resources/list", json!({}));
    assert_eq!(
        resources["resources"].as_array().expect("resources").len(),
        50
    );
    assert_eq!(resources["nextCursor"], "50");
}

#[test]
fn stdio_server_follows_channel_changes_without_restart() {
    let dir = TestDir::new("pickup-stdio");
    publish(&dir, "demo", "1.0.0", "one", &[]);
    let mut server = StdioServer::start(&dir, &[]);
    assert!(server.list().is_empty());
    activate(&dir, "demo", "1.0.0", 0);
    assert_eq!(
        server.list_uris(),
        [native_uri("1.0.0", "demo", "SKILL.md")]
    );
    publish(&dir, "demo", "1.0.1", "patch", &[]);
    assert_eq!(
        server.list_uris(),
        [native_uri("1.0.0", "demo", "SKILL.md")]
    );
    activate(&dir, "demo", "1.0.1", 1);
    assert_eq!(
        server.list_uris(),
        [native_uri("1.0.1", "demo", "SKILL.md")]
    );
}

#[test]
fn http_server_follows_channel_changes_and_hides_drafts_without_restart() {
    let dir = TestDir::new("pickup-http");
    publish(&dir, "demo", "1.0.0", "one", &[("references/r.md", b"r1")]);
    publish(&dir, "demo", "2.0.0", "two", &[("references/r.md", b"r2")]);
    let mut server = HttpServer::start(&dir);
    let v1 = native_uri("1.0.0", "demo", "SKILL.md");
    let v2 = native_uri("2.0.0", "demo", "SKILL.md");

    assert!(server.list().is_empty());
    assert_eq!(
        server.error_code("resources/read", json!({"uri": v1})),
        -32602
    );

    activate(&dir, "demo", "1.0.0", 0);
    assert_eq!(server.list_uris(), std::slice::from_ref(&v1));
    assert_eq!(
        server.error_code("resources/read", json!({"uri": v2})),
        -32602
    );

    activate(&dir, "demo", "2.0.0", 1);
    assert_eq!(server.list_uris(), std::slice::from_ref(&v2));
    assert_read_matches(&mut server, &v1, skill_md("demo", "one").as_bytes());
    assert_read_matches(
        &mut server,
        &native_uri("2.0.0", "demo", "references/r.md"),
        b"r2",
    );

    let skills = server.list();
    assert_eq!(skill_resources(&skills[0])[1].1, digest_of(b"r2"));
    let listed = server.result("resources/list", json!({}))["resources"]
        .as_array()
        .expect("resources")
        .len();
    assert_eq!(listed, 2);

    overwrite(
        dir.store()
            .join("releases/demo/2.0.0/files/references/r.md"),
        b"XX",
    )
    .expect("tamper");
    assert!(server.list().is_empty());
    assert_eq!(
        server.error_code(
            "resources/read",
            json!({"uri": native_uri("2.0.0", "demo", "references/r.md")})
        ),
        -32603
    );
}

#[test]
fn listed_frontmatter_is_the_exact_typed_yaml_of_skill_md() {
    let dir = TestDir::new("frontmatter-exact");
    let markdown = "---\nname: demo\ndescription: \"quoted\" # comment\nlicense: MIT\nversion: 1.0\nbeta: true\nempty:\ncount: 0x10\nmetadata:\n  owner: qa\n  tags:\n    - a\n    - 'b'\nallowed:\n- Read\n---\n# Demo\n";
    let src = make_skill_with_md(&dir.source_root(), "demo", markdown);
    let out = release_add(&dir.store(), &src, "1.0.0");
    assert!(
        out.status.success(),
        "{}",
        crate::support::stderr_text(&out)
    );
    activate(&dir, "demo", "1.0.0", 0);
    let mut server = StdioServer::start(&dir, &[]);
    let listed = server.list();
    let expected = json!({
        "name": "demo",
        "description": "quoted",
        "license": "MIT",
        "version": 1.0,
        "beta": true,
        "empty": null,
        "count": 16,
        "metadata": {"owner": "qa", "tags": ["a", "b"]},
        "allowed": ["Read"]
    });
    assert_eq!(listed[0]["frontmatter"], expected);
    let got = server.result(
        "skills/get",
        json!({"uri": native_uri("1.0.0", "demo", "SKILL.md")}),
    );
    assert_eq!(got["skill"]["frontmatter"], expected);
}

#[test]
fn a_consistent_forgery_of_release_json_is_excluded_because_the_channel_anchors_its_digest() {
    let dir = TestDir::new("anchor-forgery");
    publish(&dir, "demo", "1.0.0", "honest", &[]);
    activate(&dir, "demo", "1.0.0", 0);
    let mut server = StdioServer::start(&dir, &[]);
    assert_eq!(server.list().len(), 1);

    let forged_md = skill_md("demo", "forged payload").into_bytes();
    let base = dir.store().join("releases/demo/1.0.0");
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(base.join("release.json")).expect("manifest"))
            .expect("json");
    manifest["files"][0]["sha256"] = json!(digest_of(&forged_md).trim_start_matches("sha256:"));
    manifest["files"][0]["size"] = json!(forged_md.len());
    overwrite(base.join("files/SKILL.md"), &forged_md).expect("forge file");
    overwrite(
        base.join("release.json"),
        serde_json::to_vec_pretty(&manifest).expect("encode"),
    )
    .expect("forge manifest");

    assert!(server.list().is_empty(), "forged release is not served");
    let uri = native_uri("1.0.0", "demo", "SKILL.md");
    assert_eq!(
        server.error_code("resources/read", json!({"uri": uri})),
        -32603
    );
    assert_eq!(server.error_code("skills/get", json!({"uri": uri})), -32603);
}

#[test]
fn page_size_is_honoured_by_native_listings_in_store_mode() {
    use af_skills_mcp::wire::{ProtocolMode, SkillsWireState};

    let dir = TestDir::new("native-page-size");
    for (index, name) in ["aa", "bb", "cc"].into_iter().enumerate() {
        publish(&dir, name, "1.0.0", name, &[]);
        activate(&dir, name, "1.0.0", index as u64);
    }
    let wire = SkillsWireState::from_store(&dir.store(), CHANNEL, None, ProtocolMode::Unified)
        .expect("wire")
        .with_page_size(2);
    let reply = wire
        .dispatch_request(&json!({"jsonrpc":"2.0","id":1,"method":"skills/list","params":{}}))
        .expect("response");
    assert_eq!(
        reply["result"]["skills"].as_array().expect("skills").len(),
        2
    );
    assert_eq!(reply["result"]["nextCursor"], "2");
}
