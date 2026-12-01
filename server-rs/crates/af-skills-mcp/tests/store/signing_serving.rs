use std::fs;

use af_skill_bundle::store::keys::VerifyingKey;
use af_skill_bundle::store::signing::{ChannelEnvelope, ReleaseEnvelope};
use af_skills_mcp::wire::{
    CacheScope, MAX_TTL_MS, MIN_TTL_MS, ProtocolMode, SkillsWireState, clamp_ttl_ms,
};
use serde_json::{Value, json};

use crate::support::{
    CHANNEL, HttpServer, Rpc, StdioServer, TestDir, activate, cli, make_skill, native, native_uri,
    overwrite, path_str, publish, stderr_text, stdout_json,
};

const REVISION: &str = "com.agentflow.skills/revision";
const CHANNEL_META: &str = "com.agentflow.skills/channel";
const SIGNATURE_STATUS: &str = "com.agentflow.skills/channelSignature";
const EXCLUDED: &str = "com.agentflow.skills/excluded";
const RELEASE_META: &str = "com.agentflow.skills/release";

struct Signer {
    private: String,
    public: VerifyingKey,
}

fn generate_signer(dir: &TestDir) -> Signer {
    let private = dir.path().join("dev.key");
    let public = dir.path().join("dev.pub");
    stdout_json(&cli(&[
        "key",
        "generate",
        "--out-private",
        path_str(&private),
        "--out-public",
        path_str(&public),
    ]));
    Signer {
        private: path_str(&private).to_string(),
        public: VerifyingKey::read(&public).expect("public key"),
    }
}

fn sign_release(dir: &TestDir, signer: &Signer, skill: &str, version: &str) {
    let out = cli(&[
        "release",
        "sign",
        "--store",
        path_str(&dir.store()),
        "--skill",
        skill,
        "--version",
        version,
        "--key",
        &signer.private,
    ]);
    assert!(out.status.success(), "{}", stderr_text(&out));
}

fn signed_activate(dir: &TestDir, signer: &Signer, specs: &[&str], expect: u64) {
    let expect = expect.to_string();
    let store = dir.store();
    let mut args = vec![
        "channel",
        "set",
        "--store",
        path_str(&store),
        "--channel",
        CHANNEL,
    ];
    args.extend(["--expect-revision", &expect, "--key", &signer.private]);
    for spec in specs {
        args.extend(["--set", spec]);
    }
    let out = cli(&args);
    assert!(out.status.success(), "{}", stderr_text(&out));
}

fn revoke(dir: &TestDir, release: &str, expect: u64) {
    let out = cli(&[
        "channel",
        "revoke",
        "--store",
        path_str(&dir.store()),
        "--channel",
        CHANNEL,
        "--release",
        release,
        "--reason",
        "leaked",
        "--expect-revision",
        &expect.to_string(),
    ]);
    assert!(out.status.success(), "{}", stderr_text(&out));
}

fn tamper_skill_md(dir: &TestDir, name: &str, version: &str) {
    let path = dir
        .store()
        .join(format!("releases/{name}/{version}/files/SKILL.md"));
    overwrite(path, "tampered").expect("tamper");
}

fn list_page(wire: &SkillsWireState, cursor: Option<&str>) -> Value {
    let mut params = json!({});
    if let Some(cursor) = cursor {
        params["cursor"] = json!(cursor);
    }
    let request = json!({"jsonrpc":"2.0","id":1,"method":"skills/list","params":native(params)});
    let reply = wire.dispatch_request(&request).expect("response");
    assert!(reply.get("error").is_none(), "{reply}");
    reply["result"].clone()
}

#[test]
fn a_signed_channel_and_signed_releases_are_served_in_meta() {
    let dir = TestDir::new("meta-signed");
    publish(&dir, "alpha", "1.0.0", "a", &[("references/x.md", b"x\n")]);
    publish(&dir, "beta", "1.0.0", "b", &[]);
    let signer = generate_signer(&dir);
    sign_release(&dir, &signer, "alpha", "1.0.0");
    signed_activate(&dir, &signer, &["alpha@1.0.0", "beta@1.0.0"], 0);

    let mut server = StdioServer::start(&dir, &[]);
    let result = server.result("skills/list", json!({}));
    let meta = &result["_meta"];
    assert_eq!(meta[REVISION], 1);
    assert_eq!(meta[SIGNATURE_STATUS], "signed");
    assert_eq!(meta[EXCLUDED], json!([]));
    let channel = ChannelEnvelope::parse(&serde_json::to_vec(&meta[CHANNEL_META]).expect("json"))
        .expect("channel envelope");
    channel
        .verify(std::slice::from_ref(&signer.public))
        .expect("channel signature verifies");
    assert_eq!(channel.channel.revision, 1);
    assert_eq!(channel.channel.active.len(), 2);

    let skills = result["skills"].as_array().expect("skills");
    let alpha = skills
        .iter()
        .find(|s| s["uri"].as_str().is_some_and(|u| u.contains("/alpha/")))
        .expect("alpha");
    let release =
        ReleaseEnvelope::parse(&serde_json::to_vec(&alpha["_meta"][RELEASE_META]).expect("json"))
            .expect("release envelope");
    release
        .verify(std::slice::from_ref(&signer.public))
        .expect("release signature verifies");
    let on_disk = fs::read(dir.store().join("releases/alpha/1.0.0/release.sig.json")).expect("sig");
    assert_eq!(
        alpha["_meta"][RELEASE_META],
        serde_json::from_slice::<Value>(&on_disk).expect("sig json")
    );
    let beta = skills
        .iter()
        .find(|s| s["uri"].as_str().is_some_and(|u| u.contains("/beta/")))
        .expect("beta");
    assert!(
        beta.get("_meta").is_none(),
        "an unsigned release carries no release envelope"
    );

    let got = server.result(
        "skills/get",
        json!({"uri": native_uri("1.0.0", "alpha", "SKILL.md")}),
    );
    assert_eq!(got["_meta"][REVISION], 1);
    assert_eq!(got["_meta"][SIGNATURE_STATUS], "signed");
    assert_eq!(
        got["skill"]["_meta"][RELEASE_META],
        alpha["_meta"][RELEASE_META]
    );
}

#[test]
fn an_unsigned_channel_is_reported_as_unsigned_not_omitted_silently() {
    let dir = TestDir::new("meta-unsigned");
    publish(&dir, "alpha", "1.0.0", "a", &[]);
    activate(&dir, "alpha", "1.0.0", 0);
    let mut server = StdioServer::start(&dir, &[]);
    let result = server.result("skills/list", json!({}));
    assert_eq!(result["_meta"][REVISION], 1);
    assert_eq!(result["_meta"][SIGNATURE_STATUS], "unsigned");
    assert!(result["_meta"].get(CHANNEL_META).is_none());
    assert!(result["skills"][0].get("_meta").is_none());
}

#[test]
fn a_signature_that_does_not_match_the_channel_is_a_mismatch_and_never_attached() {
    let dir = TestDir::new("meta-mismatch");
    publish(&dir, "alpha", "1.0.0", "a", &[]);
    publish(&dir, "alpha", "1.1.0", "b", &[]);
    let signer = generate_signer(&dir);
    signed_activate(&dir, &signer, &["alpha@1.0.0"], 0);
    activate(&dir, "alpha", "1.1.0", 1);

    let mut server = StdioServer::start(&dir, &[]);
    let result = server.result("skills/list", json!({}));
    assert_eq!(result["_meta"][REVISION], 2);
    assert_eq!(result["_meta"][SIGNATURE_STATUS], "mismatch");
    assert!(
        result["_meta"].get(CHANNEL_META).is_none(),
        "a stale signature is never served as valid"
    );
}

#[test]
fn a_release_signature_that_covers_other_bytes_excludes_the_release_with_a_code() {
    let dir = TestDir::new("meta-bad-release-sig");
    publish(&dir, "alpha", "1.0.0", "a", &[]);
    publish(&dir, "beta", "1.0.0", "b", &[]);
    let signer = generate_signer(&dir);
    sign_release(&dir, &signer, "alpha", "1.0.0");
    sign_release(&dir, &signer, "beta", "1.0.0");
    activate(&dir, "alpha", "1.0.0", 0);
    activate(&dir, "beta", "1.0.0", 1);
    let alpha_sig = dir.store().join("releases/alpha/1.0.0/release.sig.json");
    let beta_sig = dir.store().join("releases/beta/1.0.0/release.sig.json");
    overwrite(&beta_sig, fs::read(&alpha_sig).expect("alpha sig")).expect("swap signature");

    let mut server = StdioServer::start(&dir, &[]);
    let result = server.result("skills/list", json!({}));
    assert_eq!(result["skills"].as_array().expect("skills").len(), 1);
    assert_eq!(
        result["_meta"][EXCLUDED],
        json!([{"release": "beta@1.0.0", "code": "signature_mismatch"}])
    );

    overwrite(&beta_sig, b"{broken").expect("break signature");
    let result = server.result("skills/list", json!({}));
    assert_eq!(
        result["_meta"][EXCLUDED],
        json!([{"release": "beta@1.0.0", "code": "invalid_signature_file"}])
    );
}

#[test]
fn releases_that_fail_verification_are_listed_as_excluded_with_a_code() {
    let dir = TestDir::new("meta-excluded");
    publish(&dir, "alpha", "1.0.0", "a", &[]);
    publish(&dir, "beta", "1.0.0", "b", &[]);
    publish(&dir, "gamma", "1.0.0", "c", &[]);
    for (index, name) in ["alpha", "beta", "gamma"].into_iter().enumerate() {
        activate(&dir, name, "1.0.0", index as u64);
    }
    tamper_skill_md(&dir, "beta", "1.0.0");

    let wire = SkillsWireState::from_store(&dir.store(), CHANNEL, None, ProtocolMode::Unified)
        .expect("wire")
        .with_page_size(1);
    let first = list_page(&wire, None);
    let second = list_page(&wire, first["nextCursor"].as_str());
    for page in [&first, &second] {
        assert_eq!(
            page["_meta"][EXCLUDED],
            json!([{"release": "beta@1.0.0", "code": "integrity_mismatch"}]),
            "every page repeats the exclusions"
        );
    }
    assert_eq!(first["skills"].as_array().expect("skills").len(), 1);
    assert!(
        second.get("nextCursor").is_none(),
        "two verified skills fit in two pages"
    );
}

#[test]
fn every_page_of_a_list_carries_the_same_revision_and_a_changed_revision_is_visible() {
    let dir = TestDir::new("meta-pages");
    for (index, name) in ["aa", "bb", "cc", "dd", "ee"].into_iter().enumerate() {
        publish(&dir, name, "1.0.0", name, &[]);
        activate(&dir, name, "1.0.0", index as u64);
    }
    let wire = SkillsWireState::from_store(&dir.store(), CHANNEL, None, ProtocolMode::Unified)
        .expect("wire")
        .with_page_size(2);
    let mut cursor: Option<String> = None;
    let mut revisions = Vec::new();
    let mut seen = 0;
    loop {
        let page = list_page(&wire, cursor.as_deref());
        revisions.push(page["_meta"][REVISION].clone());
        seen += page["skills"].as_array().expect("skills").len();
        match page["nextCursor"].as_str() {
            Some(next) => cursor = Some(next.to_string()),
            None => break,
        }
    }
    assert_eq!(seen, 5);
    assert_eq!(revisions, vec![json!(5); 3]);

    publish(&dir, "ff", "1.0.0", "ff", &[]);
    let first = list_page(&wire, None);
    activate(&dir, "ff", "1.0.0", 5);
    let second = list_page(&wire, first["nextCursor"].as_str());
    assert_eq!(first["_meta"][REVISION], 5);
    assert_eq!(
        second["_meta"][REVISION], 6,
        "a client sees the revision move between pages"
    );
}

#[test]
fn a_revoked_release_is_never_served_listed_or_readable() {
    let dir = TestDir::new("revoked-serving");
    publish(
        &dir,
        "alpha",
        "1.0.0",
        "old",
        &[("references/x.md", b"x\n")],
    );
    publish(&dir, "alpha", "1.1.0", "new", &[]);
    activate(&dir, "alpha", "1.0.0", 0);
    activate(&dir, "alpha", "1.1.0", 1);
    let old_skill = native_uri("1.0.0", "alpha", "SKILL.md");
    let old_ref = native_uri("1.0.0", "alpha", "references/x.md");

    let mut server = StdioServer::start(&dir, &[]);
    assert_eq!(
        server.read(&old_skill)["mimeType"],
        "text/markdown",
        "retained before revoking"
    );
    revoke(&dir, "alpha@1.0.0", 2);
    for uri in [&old_skill, &old_ref] {
        assert_eq!(
            server.error_code("resources/read", json!({"uri": uri})),
            -32602
        );
    }
    assert_eq!(
        server.error_code("skills/get", json!({"uri": old_skill})),
        -32602
    );
    let err = server.call("skills/get", json!({"uri": old_skill}));
    assert!(
        err["error"]["message"]
            .as_str()
            .expect("message")
            .contains("revoked")
    );
    assert_eq!(
        server.list_uris(),
        vec![native_uri("1.1.0", "alpha", "SKILL.md")]
    );
    assert_eq!(
        server.read(&native_uri("1.1.0", "alpha", "SKILL.md"))["mimeType"],
        "text/markdown"
    );

    revoke(&dir, "alpha@1.1.0", 3);
    assert!(
        server.list().is_empty(),
        "revoking the active release leaves the skill inactive"
    );
    assert_eq!(
        server.error_code(
            "skills/get",
            json!({"uri": native_uri("1.1.0", "alpha", "SKILL.md")})
        ),
        -32602
    );
    let list = server.result("skills/list", json!({}));
    assert_eq!(list["_meta"][REVISION], 4);
    assert_eq!(list["_meta"][EXCLUDED], json!([]));
}

#[test]
fn a_revoked_release_is_gone_from_the_standard_surface_too() {
    let dir = TestDir::new("revoked-standard");
    publish(&dir, "alpha", "1.0.0", "old", &[]);
    activate(&dir, "alpha", "1.0.0", 0);
    revoke(&dir, "alpha@1.0.0", 1);
    let mut server = StdioServer::start(&dir, &[]);
    let resources = server.result("resources/list", json!({}));
    assert_eq!(resources["resources"], json!([]));
    assert_eq!(
        server.error_code(
            "resources/read",
            json!({"uri": "skill://desk/alpha/1.0.0/SKILL.md"})
        ),
        -32602
    );
}

#[test]
fn http_results_are_private_and_stdio_results_stay_public() {
    let dir = TestDir::new("cache-scope");
    publish(&dir, "alpha", "1.0.0", "a", &[]);
    activate(&dir, "alpha", "1.0.0", 0);
    let uri = native_uri("1.0.0", "alpha", "SKILL.md");

    let mut http = HttpServer::start(&dir);
    for (method, params) in [
        ("skills/list", json!({})),
        ("skills/get", json!({"uri": uri})),
        ("resources/read", json!({"uri": uri})),
        ("resources/list", json!({})),
        ("server/discover", json!({})),
    ] {
        let result = http.result(method, params);
        assert_eq!(result["cacheScope"], "private", "{method}");
        assert_eq!(result["resultType"], "complete", "{method}");
    }

    let mut stdio = StdioServer::start(&dir, &[]);
    for (method, params) in [
        ("skills/list", json!({})),
        ("skills/get", json!({"uri": uri})),
        ("resources/read", json!({"uri": uri})),
    ] {
        assert_eq!(
            stdio.result(method, params)["cacheScope"],
            "public",
            "{method}"
        );
    }
}

#[test]
fn the_scoped_dispatcher_stamps_only_complete_cacheable_results() {
    let dir = TestDir::new("cache-scope-direct");
    publish(&dir, "alpha", "1.0.0", "a", &[]);
    activate(&dir, "alpha", "1.0.0", 0);
    let wire = SkillsWireState::from_store(&dir.store(), CHANNEL, None, ProtocolMode::Unified)
        .expect("wire");
    let call = |method: &str, scope: CacheScope| {
        let request = json!({"jsonrpc":"2.0","id":1,"method":method,"params":native(json!({}))});
        wire.dispatch_request_scoped(&request, scope)
            .expect("reply")["result"]
            .clone()
    };
    assert_eq!(
        call("skills/list", CacheScope::Private)["cacheScope"],
        "private"
    );
    assert_eq!(
        call("skills/list", CacheScope::Public)["cacheScope"],
        "public"
    );
    assert!(
        call("ping", CacheScope::Private)
            .get("cacheScope")
            .is_none()
    );
}

#[test]
fn ttl_is_clamped_to_the_documented_server_range() {
    assert_eq!((MIN_TTL_MS, MAX_TTL_MS), (1_000, 3_600_000));
    assert_eq!(clamp_ttl_ms(0), MIN_TTL_MS);
    assert_eq!(clamp_ttl_ms(MIN_TTL_MS - 1), MIN_TTL_MS);
    assert_eq!(clamp_ttl_ms(MIN_TTL_MS), MIN_TTL_MS);
    assert_eq!(clamp_ttl_ms(60_000), 60_000);
    assert_eq!(clamp_ttl_ms(MAX_TTL_MS), MAX_TTL_MS);
    assert_eq!(clamp_ttl_ms(MAX_TTL_MS + 1), MAX_TTL_MS);
    assert_eq!(clamp_ttl_ms(u64::MAX), MAX_TTL_MS);

    let dir = TestDir::new("ttl");
    publish(&dir, "alpha", "1.0.0", "a", &[]);
    activate(&dir, "alpha", "1.0.0", 0);
    for (flag, advertised) in [("1", 1_000), ("60000", 60_000), ("99999999999", 3_600_000)] {
        let mut server = StdioServer::start(&dir, &["--ttl-ms", flag]);
        let result = server.result("skills/list", json!({}));
        assert_eq!(result["ttlMs"], advertised, "--ttl-ms {flag}");
    }
    let mut default_server = StdioServer::start(&dir, &[]);
    assert_eq!(
        default_server.result("skills/list", json!({}))["ttlMs"],
        300_000
    );
}

#[test]
fn a_malformed_ttl_flag_is_a_usage_error() {
    let dir = TestDir::new("ttl-bad");
    publish(&dir, "alpha", "1.0.0", "a", &[]);
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_desk-skills"))
        .args([
            "--store",
            path_str(&dir.store()),
            "--channel",
            CHANNEL,
            "--ttl-ms",
            "soon",
        ])
        .env_clear()
        .stdin(std::process::Stdio::null())
        .output()
        .expect("run");
    assert_eq!(out.status.code(), Some(2));
    assert!(stderr_text(&out).contains("--ttl-ms"));
}

#[test]
fn a_skill_with_manifest_yaml_is_served_with_the_manifest_as_a_resource() {
    let dir = TestDir::new("manifest-served");
    let src = make_skill(
        &dir.source_root(),
        "alpha",
        "body",
        &[(
            "manifest.yaml",
            b"name: alpha\nhost_delivery: none\ninject: []\n",
        )],
    );
    let out = crate::support::release_add(&dir.store(), &src, "1.0.0");
    assert!(out.status.success(), "{}", stderr_text(&out));
    activate(&dir, "alpha", "1.0.0", 0);
    let mut server = StdioServer::start(&dir, &[]);
    let list = server.list();
    let uris: Vec<&str> = list[0]["resources"]
        .as_array()
        .expect("resources")
        .iter()
        .map(|r| r["uri"].as_str().expect("uri"))
        .collect();
    assert!(uris.contains(&native_uri("1.0.0", "alpha", "manifest.yaml").as_str()));
    let manifest = server.read(&native_uri("1.0.0", "alpha", "manifest.yaml"));
    assert!(
        manifest["text"]
            .as_str()
            .expect("text")
            .starts_with("name: alpha")
    );
}

#[test]
fn a_pruned_release_is_no_longer_served_by_uri() {
    let dir = TestDir::new("pruned-serving");
    for (index, version) in ["1.0.0", "1.1.0", "1.2.0"].into_iter().enumerate() {
        publish(&dir, "alpha", version, version, &[]);
        activate(&dir, "alpha", version, index as u64);
    }
    let old = native_uri("1.0.0", "alpha", "SKILL.md");
    let mut server = StdioServer::start(&dir, &[]);
    assert_eq!(server.read(&old)["mimeType"], "text/markdown");
    let out = cli(&[
        "channel",
        "prune",
        "--store",
        path_str(&dir.store()),
        "--channel",
        CHANNEL,
        "--keep-latest",
        "2",
        "--expect-revision",
        "3",
    ]);
    assert!(out.status.success(), "{}", stderr_text(&out));
    assert_eq!(
        server.error_code("resources/read", json!({"uri": old})),
        -32602
    );
    let refused = server.call("skills/get", json!({"uri": old}));
    assert_eq!(refused["error"]["code"], -32602);
    assert!(
        refused["error"]["message"]
            .as_str()
            .expect("message")
            .contains("never published or pruned")
    );
    assert_eq!(
        server.read(&native_uri("1.1.0", "alpha", "SKILL.md"))["mimeType"],
        "text/markdown"
    );
}
