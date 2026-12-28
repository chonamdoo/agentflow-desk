mod common;

use std::fs;

use af_skill_bundle::store::signing::ReleaseEnvelope;
use af_skills_sync::{BotSkillPin, RunRefusal, SkillsSync, TrustAnchors, TrustKeyError};
use common::{Fixture, HTTP_TOKEN, HttpServer, Probe, RecordingAf, skill_md, status_json};
use serde_json::{Value, json};

fn synced(fixture: &Fixture, af: &std::sync::Arc<RecordingAf>) -> SkillsSync {
    fixture.write_stdio_config();
    fixture.service(std::sync::Arc::clone(af))
}

fn first_rejection(status: &Value) -> String {
    status["rejected"][0]["reason"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

fn two_skill_fixture(label: &str) -> Fixture {
    let fixture = Fixture::new(label);
    fixture.publish_signed(
        "alpha",
        "1.0.0",
        "a",
        &[("references/notes.md", b"notes\n")],
    );
    fixture.publish_signed("beta", "1.0.0", "b", &[]);
    fixture.activate(&["alpha@1.0.0", "beta@1.0.0"], 0, true);
    fixture
}

#[test]
fn a_signed_channel_is_put_into_core_one_release_at_a_time_with_the_exact_bytes() {
    let fixture = two_skill_fixture("happy");
    let af = RecordingAf::new();
    let service = synced(&fixture, &af);

    let report = service.run_once().expect("run");

    assert_eq!(report.fault, None);
    assert_eq!(report.applied, ["alpha@1.0.0", "beta@1.0.0"]);
    let puts = af.puts();
    assert_eq!(puts.len(), 2);
    let alpha = &puts[0];
    assert_eq!(alpha.name, "alpha");
    assert_eq!(
        alpha.files.keys().map(String::as_str).collect::<Vec<_>>(),
        ["SKILL.md", "references/notes.md"]
    );
    assert_eq!(
        alpha.files["SKILL.md"],
        skill_md("alpha", "1.0.0", "a").into_bytes()
    );
    assert_eq!(alpha.files["references/notes.md"], b"notes\n");
    let envelope = ReleaseEnvelope::parse(&alpha.signature).expect("envelope file");
    envelope.verify(&[fixture.public()]).expect("verifies");
    assert_eq!(
        (
            envelope.manifest.name.as_str(),
            envelope.manifest.version.as_str()
        ),
        ("alpha", "1.0.0")
    );
    let cached = fixture
        .data_dir
        .join("skills-cache/cas/sha256")
        .join(&envelope.manifest.files[0].sha256);
    assert!(cached.is_file(), "content-addressed blob is cached");
}

#[test]
fn an_unsigned_channel_is_rejected_and_nothing_is_applied() {
    let fixture = Fixture::new("unsigned");
    fixture.publish_signed("alpha", "1.0.0", "a", &[]);
    fixture.activate(&["alpha@1.0.0"], 0, false);
    let af = RecordingAf::new();
    let service = synced(&fixture, &af);

    let report = service.run_once().expect("run");

    assert!(report.applied.is_empty());
    assert!(af.calls().is_empty());
    let status = status_json(&service);
    assert_eq!(status["state"], "error");
    assert!(first_rejection(&status).contains("unsigned"), "{status}");
    assert_eq!(status["applied"], json!([]));
}

#[test]
fn a_channel_signed_by_an_untrusted_key_is_rejected() {
    let fixture = two_skill_fixture("untrusted");
    let stranger = Fixture::new("stranger");
    let af = RecordingAf::new();
    fixture.write_stdio_config();
    let service = SkillsSync::new(&fixture.data_dir, stranger.anchors(), af.clone(), false);

    service.run_once().expect("run");

    assert!(af.calls().is_empty());
    let status = status_json(&service);
    assert_eq!(status["state"], "error");
    assert!(
        first_rejection(&status).contains("not among the trusted keys"),
        "{status}"
    );
    assert_eq!(status["lastAcceptedRevision"], Value::Null);
}

fn tamper_read(
    fixture: &Fixture,
    af: &std::sync::Arc<RecordingAf>,
    mutate: impl Fn(&mut Value) + Send + 'static,
) -> (SkillsSync, Probe<af_skills_sync::transport::StdioTransport>) {
    fixture.write_stdio_config();
    let probe = Probe::rewriting(fixture.stdio_transport(), move |method, result| {
        if method == "resources/read" {
            mutate(result);
        }
    });
    (fixture.service(af.clone()), probe)
}

#[test]
fn a_resource_whose_bytes_differ_from_the_signed_digest_is_rejected_and_nothing_is_applied() {
    let fixture = two_skill_fixture("tamper-digest");
    let af = RecordingAf::new();
    let (service, mut probe) = tamper_read(&fixture, &af, |result| {
        if let Some(text) = result["contents"][0]["text"].as_str()
            && text.contains("# beta")
        {
            let forged = text.replace("# beta", "# BETA");
            result["contents"][0]["text"] = json!(forged);
        }
    });

    service.run_with_transport(&mut probe).expect("run");

    assert!(
        af.calls().is_empty(),
        "nothing is applied, not even the intact alpha"
    );
    let status = status_json(&service);
    assert_eq!(status["state"], "error");
    let reason = first_rejection(&status);
    assert!(reason.contains("signed sha256"), "{reason}");
    assert_eq!(status["rejected"][0]["release"], "beta@1.0.0");
    assert!(
        !fixture
            .data_dir
            .join("skills-cache/releases/beta/1.0.0")
            .exists()
    );
    assert_eq!(status["applied"], json!([]));
}

#[test]
fn a_resource_of_the_wrong_length_is_rejected_by_size() {
    let fixture = two_skill_fixture("tamper-size");
    let af = RecordingAf::new();
    let (service, mut probe) = tamper_read(&fixture, &af, |result| {
        if let Some(text) = result["contents"][0]["text"].as_str() {
            result["contents"][0]["text"] = json!(format!("{text}x"));
        }
    });

    service.run_with_transport(&mut probe).expect("run");

    assert!(af.calls().is_empty());
    assert!(first_rejection(&status_json(&service)).contains("the signed size"));
}

#[test]
fn a_file_list_that_differs_from_the_signed_manifest_is_rejected_before_any_download() {
    for (label, extra) in [("extra-file", true), ("missing-file", false)] {
        let fixture = Fixture::new(label);
        fixture.publish_signed("alpha", "1.0.0", "a", &[("references/notes.md", b"n\n")]);
        fixture.activate(&["alpha@1.0.0"], 0, true);
        fixture.write_stdio_config();
        let af = RecordingAf::new();
        let mut probe = Probe::rewriting(fixture.stdio_transport(), move |method, result| {
            if method != "skills/list" {
                return;
            }
            let resources = result["skills"][0]["resources"]
                .as_array_mut()
                .expect("resources");
            if extra {
                let root = resources[0]["uri"]
                    .as_str()
                    .expect("uri")
                    .replace("SKILL.md", "references/evil.md");
                resources.push(
                    json!({"uri": root, "digest": format!("sha256:{}", "0".repeat(64)), "size": 1}),
                );
            } else {
                resources.pop();
            }
        });
        let service = fixture.service(af.clone());

        service.run_with_transport(&mut probe).expect("run");

        assert!(af.calls().is_empty(), "{label}");
        assert_eq!(probe.count("resources/read"), 0, "{label}");
        assert!(
            first_rejection(&status_json(&service)).contains("signed manifest"),
            "{label}"
        );
    }
}

#[test]
fn a_release_whose_signature_does_not_verify_is_rejected_before_any_download() {
    let fixture = Fixture::new("forged-release");
    fixture.publish_signed("alpha", "1.0.0", "a", &[]);
    fixture.activate(&["alpha@1.0.0"], 0, true);
    fixture.write_stdio_config();
    let af = RecordingAf::new();
    let mut probe = Probe::rewriting(fixture.stdio_transport(), |method, result| {
        if method != "skills/list" {
            return;
        }
        let meta_key = "com.agentflow.skills/release";
        let sig = result["skills"][0]["_meta"][meta_key]["sig"]
            .as_str()
            .expect("sig")
            .to_string();
        let flipped = if sig.starts_with('0') { "1" } else { "0" };
        result["skills"][0]["_meta"][meta_key]["sig"] = json!(format!("{flipped}{}", &sig[1..]));
    });
    let service = fixture.service(af.clone());

    service.run_with_transport(&mut probe).expect("run");

    assert!(af.calls().is_empty());
    assert_eq!(probe.count("resources/read"), 0);
    assert!(first_rejection(&status_json(&service)).contains("does not verify"));
}

#[test]
fn a_get_reply_that_differs_from_the_signed_manifest_is_rejected() {
    let fixture = two_skill_fixture("get-differs");
    fixture.write_stdio_config();
    let af = RecordingAf::new();
    let mut probe = Probe::rewriting(fixture.stdio_transport(), |method, result| {
        if method == "skills/get" {
            result["skill"]["resources"]
                .as_array_mut()
                .expect("resources")
                .pop();
        }
    });
    let service = fixture.service(af.clone());

    service.run_with_transport(&mut probe).expect("run");

    assert!(af.calls().is_empty());
    assert!(first_rejection(&status_json(&service)).contains("signed manifest"));
}

fn rebuilt_older_store(fixture: &Fixture, pick: &str) {
    fixture.wipe_store();
    fixture.publish_signed("alpha", "1.0.0", "a", &[]);
    fixture.publish_signed("alpha", "1.1.0", "a2", &[]);
    fixture.publish_signed("beta", "1.0.0", "b", &[]);
    fixture.activate(&[pick], 0, true);
}

#[test]
fn a_lower_channel_revision_than_the_last_accepted_one_is_rejected() {
    let fixture = Fixture::new("rollback");
    fixture.publish_signed("alpha", "1.0.0", "a", &[]);
    fixture.publish_signed("alpha", "1.1.0", "a2", &[]);
    fixture.activate(&["alpha@1.0.0"], 0, true);
    fixture.activate(&["alpha@1.1.0"], 1, true);
    let af = RecordingAf::new();
    let service = synced(&fixture, &af);
    service.run_once().expect("first run");
    assert_eq!(status_json(&service)["lastAcceptedRevision"], 2);
    af.clear();

    rebuilt_older_store(&fixture, "alpha@1.0.0");
    service.run_once().expect("second run");

    assert!(af.calls().is_empty());
    let status = status_json(&service);
    assert_eq!(status["state"], "error");
    assert!(
        first_rejection(&status).contains("lower than the last accepted"),
        "{status}"
    );
    assert_eq!(status["lastAcceptedRevision"], 2);
    assert_eq!(status["applied"][0]["release"], "alpha@1.1.0");
}

#[test]
fn the_same_revision_with_a_different_signed_state_is_rejected() {
    let fixture = Fixture::new("conflict");
    fixture.publish_signed("alpha", "1.0.0", "a", &[]);
    fixture.publish_signed("beta", "1.0.0", "b", &[]);
    fixture.activate(&["alpha@1.0.0"], 0, true);
    let af = RecordingAf::new();
    let service = synced(&fixture, &af);
    service.run_once().expect("first run");
    af.clear();

    fixture.wipe_store();
    fixture.publish_signed("alpha", "1.0.0", "a", &[]);
    fixture.publish_signed("beta", "1.0.0", "b", &[]);
    fixture.activate(&["beta@1.0.0"], 0, true);
    service.run_once().expect("second run");

    assert!(af.calls().is_empty());
    let status = status_json(&service);
    assert_eq!(status["state"], "error");
    assert!(
        first_rejection(&status).contains("differs from the state accepted"),
        "{status}"
    );
}

#[test]
fn a_revoked_release_that_is_applied_is_removed_through_af() {
    let fixture = Fixture::new("revoke");
    fixture.publish_signed("alpha", "1.0.0", "a", &[]);
    fixture.publish_signed("alpha", "1.1.0", "a2", &[]);
    fixture.activate(&["alpha@1.0.0"], 0, true);
    let af = RecordingAf::new();
    let service = synced(&fixture, &af);
    service.run_once().expect("first run");
    assert_eq!(af.calls(), ["put alpha"]);
    af.clear();

    fixture.revoke("alpha@1.0.0", Some("alpha@1.1.0"), 1);
    let report = service.run_once().expect("second run");

    assert_eq!(report.removed, ["alpha@1.0.0"]);
    assert_eq!(af.calls(), ["remove alpha", "put alpha"]);
    let status = status_json(&service);
    assert_eq!(status["applied"][0]["release"], "alpha@1.1.0");
    assert!(
        !fixture
            .data_dir
            .join("skills-cache/releases/alpha/1.0.0")
            .exists()
    );

    af.clear();
    service.run_once().expect("third run");
    assert!(af.calls().is_empty(), "revocation is not repeated");
}

#[test]
fn a_revocation_of_something_never_applied_is_still_removed_once() {
    let fixture = Fixture::new("revoke-unapplied");
    fixture.publish_signed("alpha", "1.0.0", "a", &[]);
    fixture.publish_signed("alpha", "1.1.0", "a2", &[]);
    fixture.activate(&["alpha@1.0.0"], 0, true);
    fixture.revoke("alpha@1.0.0", Some("alpha@1.1.0"), 1);
    let af = RecordingAf::new();
    let service = synced(&fixture, &af);

    service.run_once().expect("run");

    assert_eq!(
        af.calls(),
        ["remove alpha", "put alpha"],
        "core may hold a revoked release the state does not know about"
    );
    assert_eq!(
        status_json(&service)["applied"][0]["release"],
        "alpha@1.1.0"
    );
}

#[test]
fn a_failed_removal_of_a_revoked_release_is_reported_and_keeps_the_record() {
    let fixture = Fixture::new("revoke-fails");
    fixture.publish_signed("alpha", "1.0.0", "a", &[]);
    fixture.publish_signed("beta", "1.0.0", "b", &[]);
    fixture.activate(&["alpha@1.0.0", "beta@1.0.0"], 0, true);
    let af = RecordingAf::new();
    let service = synced(&fixture, &af);
    service.run_once().expect("first run");
    fixture.revoke("alpha@1.0.0", None, 1);
    af.fail_removes_with(Some("af: busy"));

    service.run_once().expect("second run");

    let status = status_json(&service);
    assert_eq!(status["state"], "error");
    assert!(
        first_rejection(&status).contains("removal failed"),
        "{status}"
    );
    let names: Vec<&str> = status["applied"]
        .as_array()
        .expect("applied")
        .iter()
        .filter_map(|entry| entry["name"].as_str())
        .collect();
    assert!(
        names.contains(&"alpha"),
        "still recorded so the removal is retried"
    );
}

#[test]
fn an_unchanged_revision_downloads_nothing_and_calls_af_not_at_all() {
    let fixture = two_skill_fixture("unchanged");
    let af = RecordingAf::new();
    let service = synced(&fixture, &af);
    let mut first = Probe::new(fixture.stdio_transport());
    service.run_with_transport(&mut first).expect("first run");
    assert!(first.count("skills/get") >= 2 && first.count("resources/read") >= 3);
    af.clear();

    let mut second = Probe::new(fixture.stdio_transport());
    service.run_with_transport(&mut second).expect("second run");

    assert_eq!(second.count("skills/get"), 0);
    assert_eq!(second.count("resources/read"), 0);
    assert!(second.count("skills/list") >= 1);
    assert!(af.calls().is_empty());
    assert_eq!(status_json(&service)["state"], "ok");
}

#[test]
fn a_failed_af_put_keeps_the_previous_release_shows_the_error_and_retries_from_the_cache() {
    let fixture = Fixture::new("put-fails");
    fixture.publish_signed("alpha", "1.0.0", "a", &[]);
    fixture.publish_signed("alpha", "1.1.0", "a2", &[]);
    fixture.activate(&["alpha@1.0.0"], 0, true);
    let af = RecordingAf::new();
    let service = synced(&fixture, &af);
    service.run_once().expect("first run");
    fixture.activate(&["alpha@1.1.0"], 1, true);
    af.clear();
    af.fail_puts_with(Some("hand-placed - never overwritten"));

    service.run_once().expect("second run");

    let status = status_json(&service);
    assert_eq!(status["state"], "error");
    assert_eq!(status["applied"][0]["release"], "alpha@1.0.0");
    assert_eq!(status["rejected"][0]["release"], "alpha@1.1.0");
    assert!(first_rejection(&status).contains("hand-placed"), "{status}");
    assert_eq!(status["lastAcceptedRevision"], 2);

    af.fail_puts_with(None);
    af.clear();
    let mut retry = Probe::new(fixture.stdio_transport());
    service.run_with_transport(&mut retry).expect("retry");

    assert_eq!(
        retry.count("resources/read"),
        0,
        "the retry reads the cache"
    );
    assert_eq!(af.calls(), ["put alpha"]);
    let status = status_json(&service);
    assert_eq!(status["state"], "ok");
    assert_eq!(status["applied"][0]["release"], "alpha@1.1.0");
    assert_eq!(status["rejected"], json!([]));
}

#[test]
fn without_a_config_the_feature_is_off_and_nothing_touches_the_network() {
    let fixture = two_skill_fixture("off");
    let af = RecordingAf::new();
    let service = fixture.service(af.clone());
    let mut probe = Probe::new(fixture.stdio_transport());

    let refusal = service.run_with_transport(&mut probe).expect_err("off");

    assert!(matches!(refusal, RunRefusal::Disabled(_)));
    assert!(probe.methods.is_empty());
    assert!(af.calls().is_empty());
    let status = status_json(&service);
    assert_eq!(status["enabled"], false);
    assert_eq!(status["state"], "disabled");
    assert!(
        status["reason"]
            .as_str()
            .expect("reason")
            .contains("not configured")
    );
    assert!(!fixture.data_dir.join("skills-cache").exists());
}

#[test]
fn a_disabled_flag_or_the_class_b_switch_turns_the_feature_off() {
    let fixture = two_skill_fixture("off-flag");
    fixture.write_stdio_config();
    let mut config: Value =
        serde_json::from_slice(&fs::read(fixture.data_dir.join("skills-sync.json")).expect("read"))
            .expect("json");
    config["enabled"] = json!(false);
    fs::write(
        fixture.data_dir.join("skills-sync.json"),
        serde_json::to_vec(&config).expect("encode"),
    )
    .expect("write");
    let af = RecordingAf::new();
    let flagged = fixture.service(af.clone());
    assert!(matches!(flagged.run_once(), Err(RunRefusal::Disabled(_))));
    assert_eq!(status_json(&flagged)["state"], "disabled");

    fixture.write_stdio_config();
    let switched = SkillsSync::new(&fixture.data_dir, fixture.anchors(), af.clone(), true);
    assert!(matches!(switched.run_once(), Err(RunRefusal::Disabled(_))));
    assert!(
        switched
            .status()
            .reason
            .expect("reason")
            .contains("AFDESK_B_OFF")
    );
    assert!(af.calls().is_empty());
}

#[test]
fn an_empty_compiled_key_list_refuses_everything_with_a_visible_reason_and_no_network() {
    let fixture = two_skill_fixture("no-keys");
    fixture.write_stdio_config();
    let af = RecordingAf::new();
    let service = SkillsSync::new(
        &fixture.data_dir,
        TrustAnchors::compiled(),
        af.clone(),
        false,
    );
    let mut probe = Probe::new(fixture.stdio_transport());

    service.run_with_transport(&mut probe).expect("run");

    assert!(probe.methods.is_empty());
    assert!(af.calls().is_empty());
    let status = status_json(&service);
    assert_eq!(status["state"], "error");
    assert!(
        status["reason"]
            .as_str()
            .expect("reason")
            .contains("no trusted signing key")
    );
    assert!(first_rejection(&status).contains("no trusted signing key"));
}

#[test]
fn a_corrupt_state_file_is_never_read_as_empty_and_is_left_alone() {
    let fixture = two_skill_fixture("corrupt-state");
    let af = RecordingAf::new();
    let service = synced(&fixture, &af);
    fs::create_dir_all(fixture.data_dir.join("skills-cache")).expect("dir");
    let state_file = fixture.data_dir.join("skills-cache/state.json");
    fs::write(&state_file, "{broken").expect("write");

    let report = service.run_once().expect("run");

    assert!(report.fault.expect("fault").contains("never read as empty"));
    assert!(af.calls().is_empty());
    assert_eq!(fs::read_to_string(&state_file).expect("read"), "{broken");
    assert_eq!(status_json(&service)["state"], "error");
}

#[test]
fn http_with_the_bearer_token_syncs_and_a_wrong_token_is_a_visible_transport_error() {
    let fixture = two_skill_fixture("http");
    let server = HttpServer::start(&fixture);
    let af = RecordingAf::new();
    fixture.write_http_config(server.port, "SKILLS_SYNC_TEST_UNSET_TOKEN");
    let service = fixture.service(af.clone());
    let target = af_skills_sync::config::HttpTarget {
        host: "127.0.0.1".to_string(),
        port: server.port,
        path: "/mcp".to_string(),
    };

    let mut wrong =
        af_skills_sync::transport::HttpTransport::new(target.clone(), "wrong-token".to_string())
            .expect("transport");
    service.run_with_transport(&mut wrong).expect("run");
    assert!(af.calls().is_empty());
    let status = status_json(&service);
    assert_eq!(status["state"], "error");
    assert!(
        status["lastError"]["message"]
            .as_str()
            .expect("message")
            .contains("HTTP 401")
    );

    let mut right = af_skills_sync::transport::HttpTransport::new(target, HTTP_TOKEN.to_string())
        .expect("transport");
    service.run_with_transport(&mut right).expect("run");
    assert_eq!(af.calls(), ["put alpha", "put beta"]);
    assert_eq!(status_json(&service)["state"], "ok");
}

#[test]
fn the_configured_token_variable_must_exist_and_the_failure_is_visible() {
    let fixture = two_skill_fixture("http-env");
    let server = HttpServer::start(&fixture);
    fixture.write_http_config(server.port, "SKILLS_SYNC_TEST_DEFINITELY_UNSET");
    let af = RecordingAf::new();
    let service = fixture.service(af.clone());

    service.run_once().expect("run");

    let status = status_json(&service);
    assert_eq!(status["state"], "error");
    assert!(
        status["lastError"]["message"]
            .as_str()
            .expect("message")
            .contains("is not set")
    );
    assert!(af.calls().is_empty());
}

#[test]
fn proposals_list_owner_pins_with_a_newer_verified_release_and_ignore_the_rest() {
    let fixture = Fixture::new("proposals");
    fixture.publish_signed("alpha", "1.0.0", "a", &[]);
    fixture.publish_signed("alpha", "1.2.0", "a2", &[]);
    fixture.publish_signed("beta", "1.0.0", "b", &[]);
    fixture.activate(&["alpha@1.2.0", "beta@1.0.0"], 0, true);
    let af = RecordingAf::new();
    let service = synced(&fixture, &af);
    let pin = |bot: &str, skill: &str, version: Option<&str>, by: &str| BotSkillPin {
        bot_id: bot.to_string(),
        bot_name: Some(format!("name-{bot}")),
        skill: skill.to_string(),
        pinned_version: version.map(str::to_string),
        pinned_by: by.to_string(),
    };
    let pins = vec![
        pin("b1", "alpha", Some("1.0.0"), "owner"),
        pin("b2", "alpha", Some("1.2.0"), "owner"),
        pin("b3", "alpha", Some("1.0.0"), "system"),
        pin("b4", "alpha", None, "owner"),
        pin("b5", "beta", Some("0.9.0"), "owner"),
        pin("b6", "gamma", Some("0.1.0"), "owner"),
    ];

    assert!(
        service.proposals(&pins).is_empty(),
        "nothing is verified before the first sync"
    );
    service.run_once().expect("run");
    let proposals = service.proposals(&pins);

    let listed: Vec<(&str, &str)> = proposals
        .iter()
        .map(|proposal| (proposal.bot_id.as_str(), proposal.release.as_str()))
        .collect();
    assert_eq!(listed, [("b1", "alpha@1.2.0"), ("b5", "beta@1.0.0")]);
    assert_eq!(proposals[0].pinned_version, "1.0.0");
}

#[test]
fn trust_key_add_hands_a_compiled_in_key_file_to_af_and_removes_the_temp_file() {
    let fixture = Fixture::new("trust-key");
    let af = RecordingAf::new();
    let service = fixture.service(af.clone());
    let key_id = fixture.public().id();

    let outcome = service.trust_key_add(&key_id).expect("added");

    assert_eq!(outcome.status().as_deref(), Some("added"));
    assert_eq!(af.key_files(), [fixture.public().file_contents()]);
    assert!(
        !fixture
            .data_dir
            .join(format!("skills-cache/tmp/trust-{key_id}.pub"))
            .exists()
    );
    assert_eq!(
        service
            .trust_key_add("0000000000000000")
            .expect_err("unknown"),
        TrustKeyError::UnknownKey
    );
    assert_eq!(af.calls(), ["trust-key add"]);
}

#[test]
fn interrupted_sync_leaves_healthy_cache_and_applied_release_untouched() {
    let fixture = Fixture::new("interrupted-sync");
    fixture.publish_signed("alpha", "1.0.0", "a-v1", &[]);
    fixture.publish_signed(
        "alpha",
        "1.1.0",
        "a-v2",
        &[("references/notes.md", b"notes-v2\n")],
    );
    fixture.activate(&["alpha@1.0.0"], 0, true);
    let af = RecordingAf::new();
    let service = synced(&fixture, &af);
    service.run_once().expect("first run");

    let v1_md_path = fixture
        .data_dir
        .join("skills-cache/releases/alpha/1.0.0/SKILL.md");
    let v1_env_path = fixture
        .data_dir
        .join("skills-cache/releases/alpha/1.0.0.json");
    let v1_md_before = fs::read(&v1_md_path).expect("v1 md");
    let v1_env_before = fs::read(&v1_env_path).expect("v1 env");
    af.clear();

    fixture.activate(&["alpha@1.1.0"], 1, true);
    struct InterruptSecondRead {
        inner: af_skills_sync::transport::StdioTransport,
        reads: usize,
    }
    impl af_skills_sync::transport::McpTransport for InterruptSecondRead {
        fn call(
            &mut self,
            method: &str,
            params: Value,
            name_header: Option<&str>,
        ) -> Result<Value, af_skills_sync::SyncError> {
            if method == "resources/read" {
                self.reads += 1;
                if self.reads >= 2 {
                    return Err(af_skills_sync::SyncError::Transport(
                        "connection reset mid-sync".to_string(),
                    ));
                }
            }
            self.inner.call(method, params, name_header)
        }
    }
    let mut interrupted = InterruptSecondRead {
        inner: fixture.stdio_transport(),
        reads: 0,
    };
    let report = service
        .run_with_transport(&mut interrupted)
        .expect("interrupted run");

    assert!(report.applied.is_empty());
    assert!(af.calls().is_empty());
    assert_eq!(fs::read(&v1_md_path).expect("v1 md after"), v1_md_before);
    assert_eq!(fs::read(&v1_env_path).expect("v1 env after"), v1_env_before);
    assert!(
        !fixture
            .data_dir
            .join("skills-cache/releases/alpha/1.1.0")
            .exists()
    );
    let status = status_json(&service);
    assert_eq!(status["state"], "error");
    assert_eq!(status["applied"][0]["release"], "alpha@1.0.0");
    assert!(first_rejection(&status).contains("connection reset"));
}

#[test]
fn offline_sync_keeps_verified_cache_and_does_not_call_af() {
    let fixture = Fixture::new("offline-sync");
    fixture.publish_signed("alpha", "1.0.0", "offline-ok", &[]);
    fixture.activate(&["alpha@1.0.0"], 0, true);
    let af = RecordingAf::new();
    let service = synced(&fixture, &af);
    service.run_once().expect("initial run");

    let v1_md_path = fixture
        .data_dir
        .join("skills-cache/releases/alpha/1.0.0/SKILL.md");
    let v1_env_path = fixture
        .data_dir
        .join("skills-cache/releases/alpha/1.0.0.json");
    let v1_md_before = fs::read(&v1_md_path).expect("v1 md");
    let v1_env_before = fs::read(&v1_env_path).expect("v1 env");
    af.clear();

    struct OfflineTransport;
    impl af_skills_sync::transport::McpTransport for OfflineTransport {
        fn call(
            &mut self,
            _method: &str,
            _params: Value,
            _name_header: Option<&str>,
        ) -> Result<Value, af_skills_sync::SyncError> {
            Err(af_skills_sync::SyncError::Transport(
                "network unreachable".to_string(),
            ))
        }
    }
    let mut offline = OfflineTransport;
    let report = service
        .run_with_transport(&mut offline)
        .expect("offline run");

    assert!(report.fault.expect("fault").contains("network unreachable"));
    assert!(af.calls().is_empty());
    assert_eq!(fs::read(&v1_md_path).expect("v1 md after"), v1_md_before);
    assert_eq!(fs::read(&v1_env_path).expect("v1 env after"), v1_env_before);
    assert_eq!(
        service.verified_releases(),
        vec![("alpha".to_string(), "1.0.0".to_string())]
    );
    let status = status_json(&service);
    assert_eq!(status["state"], "error");
    assert_eq!(status["applied"][0]["release"], "alpha@1.0.0");
}

#[test]
fn tampered_cached_envelope_signature_is_never_reused_for_af_put() {
    let fixture = Fixture::new("tampered-cached-env");
    fixture.publish_signed("alpha", "1.0.0", "a", &[]);
    fixture.activate(&["alpha@1.0.0"], 0, true);
    let af = RecordingAf::new();
    af.fail_puts_with(Some("temporary failure"));
    let service = synced(&fixture, &af);
    service.run_once().expect("seed cache");

    let env_path = fixture
        .data_dir
        .join("skills-cache/releases/alpha/1.0.0.json");
    let valid_bytes = fs::read(&env_path).expect("valid envelope");
    let mut tampered: Value = serde_json::from_slice(&valid_bytes).expect("json");
    let sig = tampered["sig"].as_str().expect("sig").to_string();
    let flipped = if sig.starts_with('0') { "1" } else { "0" };
    tampered["sig"] = json!(format!("{flipped}{}", &sig[1..]));
    fs::write(&env_path, serde_json::to_vec(&tampered).expect("encode")).expect("write tampered");

    af.fail_puts_with(None);
    af.clear();
    let mut probe = Probe::new(fixture.stdio_transport());
    service.run_with_transport(&mut probe).expect("retry run");

    assert!(probe.count("skills/get") >= 1);
    assert!(probe.count("resources/read") >= 1);
    let puts = af.puts();
    assert_eq!(puts.len(), 1);
    let applied_env = ReleaseEnvelope::parse(&puts[0].signature).expect("applied envelope");
    applied_env
        .verify(&[fixture.public()])
        .expect("re-verified envelope signature");
}

#[test]
fn tampered_cached_envelope_manifest_is_reverified_and_recovered() {
    let fixture = Fixture::new("tampered-cached-manifest");
    fixture.publish_signed("alpha", "1.0.0", "a", &[]);
    fixture.activate(&["alpha@1.0.0"], 0, true);
    let af = RecordingAf::new();
    af.fail_puts_with(Some("temporary failure"));
    let service = synced(&fixture, &af);
    service.run_once().expect("seed cache");

    let env_path = fixture
        .data_dir
        .join("skills-cache/releases/alpha/1.0.0.json");
    let valid_bytes = fs::read(&env_path).expect("valid envelope");
    let mut tampered: Value = serde_json::from_slice(&valid_bytes).expect("json");
    tampered["manifest"]["description"] = json!("tampered-description");
    fs::write(&env_path, serde_json::to_vec(&tampered).expect("encode")).expect("write tampered");

    af.fail_puts_with(None);
    af.clear();
    let mut probe = Probe::new(fixture.stdio_transport());
    let report = service.run_with_transport(&mut probe).expect("retry run");

    assert!(report.rejected.is_empty(), "{:?}", report.rejected);
    assert!(probe.count("skills/get") >= 1);
    assert!(probe.count("resources/read") >= 1);
    let puts = af.puts();
    assert_eq!(puts.len(), 1);
    let applied_env = ReleaseEnvelope::parse(&puts[0].signature).expect("applied envelope");
    applied_env
        .verify(&[fixture.public()])
        .expect("re-verified envelope signature");
    let recovered_bytes = fs::read(&env_path).expect("recovered envelope");
    assert_eq!(recovered_bytes, valid_bytes);
}
