mod common;

use std::fs;
use std::sync::Arc;

use af_skill_bundle::tree::sha256_lower_hex;
use common::{
    Fixture, Probe, RecordingAf, forged_channel_reply, replace_channel, skill_md, status_json,
};
use serde_json::{Value, json};

fn first_rejection(status: &Value) -> String {
    status["rejected"][0]["reason"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

fn synced(fixture: &Fixture, af: &Arc<RecordingAf>) -> af_skills_sync::SkillsSync {
    fixture.write_stdio_config();
    fixture.service(Arc::clone(af))
}

fn cas_has(fixture: &Fixture, bytes: &[u8]) -> bool {
    fixture
        .data_dir
        .join("skills-cache/cas/sha256")
        .join(sha256_lower_hex(bytes))
        .exists()
}

#[test]
fn a_transport_config_change_does_not_reset_the_anti_rollback_record() {
    let fixture = Fixture::new("identity");
    fixture.publish_signed("alpha", "1.0.0", "a", &[]);
    fixture.publish_signed("alpha", "1.1.0", "a2", &[]);
    fixture.activate(&["alpha@1.0.0"], 0, true);
    fixture.activate(&["alpha@1.1.0"], 1, true);
    let af = RecordingAf::new();
    let service = synced(&fixture, &af);
    service.run_once().expect("first run");
    assert_eq!(status_json(&service)["lastAcceptedRevision"], 2);
    af.clear();

    fixture.wipe_store();
    fixture.publish_signed("alpha", "1.0.0", "a", &[]);
    fixture.activate(&["alpha@1.0.0"], 0, true);
    let respelled = format!("{}/.", fixture.store.display());
    fixture.write_stdio_config_for_store(&respelled);
    service.run_once().expect("second run");

    assert!(af.calls().is_empty(), "{:?}", af.calls());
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
fn a_release_revoked_once_is_never_applied_even_if_a_later_state_stops_listing_the_revocation() {
    let fixture = Fixture::new("unrevoke");
    fixture.publish_signed("alpha", "1.0.0", "a", &[]);
    fixture.publish_signed("alpha", "1.1.0", "a2", &[]);
    fixture.activate(&["alpha@1.0.0"], 0, true);
    fixture.revoke("alpha@1.0.0", Some("alpha@1.1.0"), 1);
    let af = RecordingAf::new();
    let service = synced(&fixture, &af);
    service.run_once().expect("first run");
    af.clear();

    let forged = forged_channel_reply(
        &fixture,
        3,
        &["alpha@1.0.0"],
        &["alpha@1.0.0", "alpha@1.1.0"],
        &[],
    );
    let mut probe = Probe::rewriting(fixture.stdio_transport(), move |method, result| {
        if method == "skills/list" {
            replace_channel(result, 3, &forged);
        }
    });
    service.run_with_transport(&mut probe).expect("second run");

    assert!(af.calls().is_empty(), "{:?}", af.calls());
    assert_eq!(probe.count("resources/read"), 0);
    let status = status_json(&service);
    assert_eq!(status["state"], "error");
    assert_eq!(status["rejected"][0]["release"], "alpha@1.0.0");
    assert!(
        first_rejection(&status).contains("revoked and is never applied"),
        "{status}"
    );
    assert_eq!(status["lastAcceptedRevision"], 3);
    assert_eq!(status["applied"][0]["release"], "alpha@1.1.0");
}

#[test]
fn an_active_release_stays_cached_even_when_the_signed_state_does_not_retain_it() {
    let fixture = Fixture::new("gc-active");
    fixture.publish_signed("alpha", "1.0.0", "a", &[]);
    fixture.activate(&["alpha@1.0.0"], 0, true);
    let af = RecordingAf::new();
    af.fail_puts_with(Some("busy"));
    let service = synced(&fixture, &af);
    service.run_once().expect("first run");
    let cached = fixture.data_dir.join("skills-cache/releases/alpha/1.0.0");
    assert!(cached.is_dir());

    let forged = forged_channel_reply(&fixture, 2, &["alpha@1.0.0"], &[], &[]);
    let mut probe = Probe::rewriting(fixture.stdio_transport(), move |method, result| {
        if method == "skills/list" {
            replace_channel(result, 2, &forged);
        }
    });
    service.run_with_transport(&mut probe).expect("second run");

    assert!(cached.is_dir(), "an active release is never garbage");
    assert_eq!(probe.count("resources/read"), 0);
}

#[test]
fn a_release_that_is_both_active_and_revoked_is_never_applied() {
    let fixture = Fixture::new("active-and-revoked");
    fixture.publish_signed("alpha", "1.0.0", "a", &[]);
    fixture.activate(&["alpha@1.0.0"], 0, true);
    let forged = forged_channel_reply(
        &fixture,
        5,
        &["alpha@1.0.0"],
        &["alpha@1.0.0"],
        &["alpha@1.0.0"],
    );
    let af = RecordingAf::new();
    let service = synced(&fixture, &af);
    let mut probe = Probe::rewriting(fixture.stdio_transport(), move |method, result| {
        if method == "skills/list" {
            replace_channel(result, 5, &forged);
        }
    });

    service.run_with_transport(&mut probe).expect("run");

    assert_eq!(af.calls(), ["remove alpha"]);
    assert_eq!(probe.count("resources/read"), 0);
    let status = status_json(&service);
    assert_eq!(status["state"], "error");
    assert_eq!(status["rejected"][0]["release"], "alpha@1.0.0");
    assert!(
        first_rejection(&status).contains("revoked and is never applied"),
        "{status}"
    );
    assert_eq!(status["applied"], json!([]));
}

#[test]
fn a_state_file_from_the_first_schema_is_migrated_and_keeps_protecting() {
    let fixture = Fixture::new("migrate");
    fixture.publish_signed("alpha", "1.0.0", "a", &[]);
    fixture.activate(&["alpha@1.0.0"], 0, true);
    fs::create_dir_all(fixture.data_dir.join("skills-cache")).expect("dir");
    let legacy = json!({
        "schema": 1,
        "channels": {
            "stdio:old --store /gone|stable": {
                "revision": 9,
                "stateDigest": "0".repeat(64),
                "signer": fixture.public().id(),
                "active": {},
                "revoked": ["alpha@0.1.0"],
                "acceptedAtMs": 1
            }
        },
        "applied": {},
        "rejected": [],
        "lastError": null,
        "lastSyncAtMs": null,
        "lastOkAtMs": null,
        "ttlMs": null
    });
    let state_file = fixture.data_dir.join("skills-cache/state.json");
    fs::write(&state_file, legacy.to_string()).expect("write legacy");
    let af = RecordingAf::new();
    let service = synced(&fixture, &af);

    service.run_once().expect("run");

    assert!(af.calls().is_empty());
    let status = status_json(&service);
    assert!(
        first_rejection(&status).contains("lower than the last accepted"),
        "{status}"
    );
    assert_eq!(status["lastAcceptedRevision"], 9);
    let saved: Value = serde_json::from_slice(&fs::read(&state_file).expect("read")).expect("json");
    assert_eq!(saved["schema"], 3);
    assert_eq!(
        saved["channels"]["stable"]["revokedEver"],
        json!(["alpha@0.1.0"])
    );
}

#[test]
fn an_unsigned_reply_cannot_change_the_polling_period() {
    let fixture = Fixture::new("ttl");
    fixture.publish_signed("alpha", "1.0.0", "a", &[]);
    fixture.activate(&["alpha@1.0.0"], 0, false);
    let af = RecordingAf::new();
    let service = synced(&fixture, &af);
    let mut probe = Probe::rewriting(fixture.stdio_transport(), |method, result| {
        if method == "skills/list" {
            result["ttlMs"] = json!(86_400_000);
        }
    });

    service.run_with_transport(&mut probe).expect("run");

    assert_eq!(status_json(&service)["ttlMs"], Value::Null);
    assert_eq!(service.next_delay().as_secs(), 60);
}

#[test]
fn a_revoked_release_loses_its_cached_files_but_a_shared_blob_survives() {
    let fixture = Fixture::new("blobs");
    let shared: &[u8] = b"shared reference\n";
    fixture.publish_signed("alpha", "1.0.0", "a", &[("references/shared.md", shared)]);
    fixture.publish_signed("beta", "1.0.0", "b", &[("references/shared.md", shared)]);
    fixture.activate(&["alpha@1.0.0", "beta@1.0.0"], 0, true);
    let af = RecordingAf::new();
    let service = synced(&fixture, &af);
    service.run_once().expect("first run");
    let alpha_md = skill_md("alpha", "1.0.0", "a").into_bytes();
    assert!(cas_has(&fixture, &alpha_md) && cas_has(&fixture, shared));
    af.clear();

    fixture.revoke("alpha@1.0.0", None, 1);
    service.run_once().expect("second run");

    assert_eq!(af.calls(), ["remove alpha"]);
    assert!(
        !cas_has(&fixture, &alpha_md),
        "the revoked release's own blob is deleted"
    );
    assert!(
        cas_has(&fixture, shared),
        "a blob another release references stays"
    );
    assert!(
        fixture
            .data_dir
            .join("skills-cache/releases/beta/1.0.0/SKILL.md")
            .is_file()
    );
    assert!(
        !fixture
            .data_dir
            .join("skills-cache/releases/alpha")
            .join("1.0.0.json")
            .exists()
    );
    af.clear();
    service.run_once().expect("third run");
    assert!(
        af.calls().is_empty(),
        "a handled revocation is not repeated"
    );
}

#[test]
fn releases_that_left_the_channel_are_dropped_from_the_cache_and_active_ones_stay() {
    let fixture = Fixture::new("gc");
    fixture.publish_signed("alpha", "1.0.0", "a", &[]);
    fixture.publish_signed("alpha", "1.1.0", "a2", &[]);
    fixture.activate(&["alpha@1.0.0"], 0, true);
    let af = RecordingAf::new();
    let service = synced(&fixture, &af);
    service.run_once().expect("first run");
    fixture.activate(&["alpha@1.1.0"], 1, true);
    service.run_once().expect("second run");
    let old_md = skill_md("alpha", "1.0.0", "a").into_bytes();
    let new_md = skill_md("alpha", "1.1.0", "a2").into_bytes();
    assert!(
        fixture
            .data_dir
            .join("skills-cache/releases/alpha/1.0.0")
            .is_dir()
    );
    assert!(cas_has(&fixture, &old_md));

    fixture.prune(1, 2);
    service.run_once().expect("third run");

    assert!(
        !fixture
            .data_dir
            .join("skills-cache/releases/alpha/1.0.0")
            .exists()
    );
    assert!(!cas_has(&fixture, &old_md));
    assert!(
        fixture
            .data_dir
            .join("skills-cache/releases/alpha/1.1.0")
            .is_dir()
    );
    assert!(cas_has(&fixture, &new_md));
    assert_eq!(status_json(&service)["state"], "ok");
}

fn two_key_service(fixture: &Fixture, af: &Arc<RecordingAf>) -> af_skills_sync::SkillsSync {
    fixture.write_stdio_config();
    af_skills_sync::SkillsSync::new(&fixture.data_dir, fixture.both_anchors(), af.clone(), false)
}

#[test]
fn a_replay_signed_by_the_first_key_after_the_second_key_revoked_is_refused() {
    let fixture = Fixture::new("cross-signer");
    fixture.publish_signed("alpha", "1.0.0", "a", &[]);
    fixture.activate(&["alpha@1.0.0"], 0, true);
    let af = RecordingAf::new();
    let service = two_key_service(&fixture, &af);
    service.run_once().expect("first run");
    assert_eq!(af.calls(), ["put alpha"]);
    af.clear();

    fixture.sign_with_second_key(true);
    fixture.revoke("alpha@1.0.0", None, 1);
    service.run_once().expect("second run");
    assert_eq!(af.calls(), ["remove alpha"]);
    assert_eq!(status_json(&service)["lastAcceptedRevision"], 2);
    af.clear();

    fixture.sign_with_second_key(false);
    fixture.wipe_store();
    fixture.publish_signed("alpha", "1.0.0", "a", &[]);
    fixture.activate(&["alpha@1.0.0"], 0, true);
    service.run_once().expect("replay run");

    assert!(af.calls().is_empty(), "{:?}", af.calls());
    let status = status_json(&service);
    assert_eq!(status["state"], "error");
    assert!(
        first_rejection(&status).contains("lower than the last accepted"),
        "{status}"
    );
    assert_eq!(status["lastAcceptedRevision"], 2);
    assert_eq!(status["applied"], json!([]));
}

#[test]
fn a_revocation_by_one_key_binds_states_signed_by_the_other_key_at_a_higher_revision() {
    let fixture = Fixture::new("cross-signer-union");
    fixture.publish_signed("alpha", "1.0.0", "a", &[]);
    fixture.publish_signed("alpha", "1.1.0", "a2", &[]);
    fixture.activate(&["alpha@1.0.0"], 0, true);
    fixture.sign_with_second_key(true);
    fixture.revoke("alpha@1.0.0", Some("alpha@1.1.0"), 1);
    let af = RecordingAf::new();
    let service = two_key_service(&fixture, &af);
    service.run_once().expect("first run");
    af.clear();

    fixture.sign_with_second_key(false);
    let forged = forged_channel_reply(&fixture, 3, &["alpha@1.0.0"], &["alpha@1.0.0"], &[]);
    let mut probe = Probe::rewriting(fixture.stdio_transport(), move |method, result| {
        if method == "skills/list" {
            replace_channel(result, 3, &forged);
        }
    });
    service.run_with_transport(&mut probe).expect("second run");

    assert!(af.calls().is_empty(), "{:?}", af.calls());
    let status = status_json(&service);
    assert!(
        first_rejection(&status).contains("revoked and is never applied"),
        "{status}"
    );
    assert_eq!(status["lastAcceptedRevision"], 3);
}

#[test]
fn a_legitimate_key_rotation_with_a_higher_revision_is_accepted() {
    let fixture = Fixture::new("rotation");
    fixture.publish_signed("alpha", "1.0.0", "a", &[]);
    fixture.publish_signed("alpha", "1.1.0", "a2", &[]);
    fixture.activate(&["alpha@1.0.0"], 0, true);
    let af = RecordingAf::new();
    let service = two_key_service(&fixture, &af);
    service.run_once().expect("first run");
    af.clear();

    fixture.sign_with_second_key(true);
    fixture.activate(&["alpha@1.1.0"], 1, true);
    service.run_once().expect("rotated run");

    assert_eq!(af.calls(), ["put alpha"]);
    let status = status_json(&service);
    assert_eq!(status["state"], "ok");
    assert_eq!(status["lastAcceptedRevision"], 2);
    assert_eq!(status["lastSigner"], fixture.second_public().id());
    assert_eq!(status["applied"][0]["release"], "alpha@1.1.0");
}

#[test]
fn the_same_revision_with_a_different_state_from_the_other_key_is_refused() {
    let fixture = Fixture::new("cross-signer-conflict");
    fixture.publish_signed("alpha", "1.0.0", "a", &[]);
    fixture.publish_signed("beta", "1.0.0", "b", &[]);
    fixture.activate(&["alpha@1.0.0"], 0, true);
    let af = RecordingAf::new();
    let service = two_key_service(&fixture, &af);
    service.run_once().expect("first run");
    af.clear();

    fixture.sign_with_second_key(true);
    fixture.wipe_store();
    fixture.publish_signed("alpha", "1.0.0", "a", &[]);
    fixture.publish_signed("beta", "1.0.0", "b", &[]);
    fixture.activate(&["beta@1.0.0"], 0, true);
    service.run_once().expect("second run");

    assert!(af.calls().is_empty());
    assert!(first_rejection(&status_json(&service)).contains("differs from the state accepted"));
}

#[test]
fn a_per_signer_state_is_merged_per_channel_and_a_tie_with_different_states_stays_refused_until_a_higher_revision()
 {
    let fixture = Fixture::new("migrate-signers");
    fixture.publish_signed("alpha", "1.0.0", "a", &[]);
    fixture.publish_signed("alpha", "1.1.0", "a2", &[]);
    fixture.activate(&["alpha@1.0.0"], 0, true);
    let af = RecordingAf::new();
    let service = synced(&fixture, &af);
    service.run_once().expect("first run");
    let state_file = fixture.data_dir.join("skills-cache/state.json");
    let first: Value = serde_json::from_slice(&fs::read(&state_file).expect("read")).expect("json");
    let served_digest = first["channels"]["stable"]["stateDigest"].clone();
    let entry = |signer: &str, digest: &Value, revoked: &[&str]| {
        json!({
            "revision": 1,
            "stateDigest": digest,
            "signer": signer,
            "active": {},
            "revoked": revoked,
            "revokedEver": revoked,
            "acceptedAtMs": 1
        })
    };
    let mut per_signer = first.clone();
    per_signer["schema"] = json!(2);
    per_signer["channels"] = json!({
        "stable|aaaaaaaaaaaaaaaa": entry("aaaaaaaaaaaaaaaa", &served_digest, &["alpha@0.1.0"]),
        "stable|bbbbbbbbbbbbbbbb": entry("bbbbbbbbbbbbbbbb", &json!("2".repeat(64)), &["alpha@0.2.0"]),
    });
    fs::write(&state_file, per_signer.to_string()).expect("write");
    af.clear();

    service.run_once().expect("tied run");

    assert!(af.calls().is_empty());
    let status = status_json(&service);
    assert!(
        first_rejection(&status).contains("differs from the state accepted"),
        "{status}"
    );
    let saved: Value = serde_json::from_slice(&fs::read(&state_file).expect("read")).expect("json");
    assert_eq!(saved["schema"], 3);
    assert_eq!(saved["channels"].as_object().expect("channels").len(), 1);
    assert_eq!(saved["channels"]["stable"]["conflicted"], true);
    assert_eq!(
        saved["channels"]["stable"]["revokedEver"],
        json!(["alpha@0.1.0", "alpha@0.2.0"])
    );

    fixture.activate(&["alpha@1.1.0"], 1, true);
    service.run_once().expect("higher run");

    assert_eq!(af.calls(), ["put alpha"]);
    let saved: Value = serde_json::from_slice(&fs::read(&state_file).expect("read")).expect("json");
    assert_eq!(saved["channels"]["stable"]["conflicted"], false);
    assert_eq!(saved["channels"]["stable"]["revision"], 2);
}

#[test]
fn a_removal_without_an_applied_record_is_visible_as_a_lag_removal() {
    let fixture = Fixture::new("lag-removal");
    fixture.publish_signed("alpha", "1.0.0", "a", &[]);
    fixture.publish_signed("alpha", "1.1.0", "a2", &[]);
    fixture.publish_signed("beta", "1.0.0", "b", &[]);
    fixture.activate(&["alpha@1.0.0", "beta@1.0.0"], 0, true);
    let af = RecordingAf::new();
    let service = synced(&fixture, &af);
    service.run_once().expect("first run");
    fixture.revoke("beta@1.0.0", None, 1);
    service.run_once().expect("revoke applied");
    fixture.revoke("alpha@1.0.0", Some("alpha@1.1.0"), 2);
    service.run_once().expect("second revoke");

    let removed = status_json(&service)["removed"].clone();
    assert_eq!(removed[0]["release"], "beta@1.0.0");
    assert_eq!(removed[0]["reason"], "revoked");
    assert_eq!(removed[1]["release"], "alpha@1.0.0");
    assert_eq!(removed[1]["reason"], "revoked");

    let lag = Fixture::new("lag-removal-2");
    lag.publish_signed("alpha", "1.0.0", "a", &[]);
    lag.publish_signed("alpha", "1.1.0", "a2", &[]);
    lag.activate(&["alpha@1.0.0"], 0, true);
    lag.revoke("alpha@1.0.0", Some("alpha@1.1.0"), 1);
    let af = RecordingAf::new();
    let service = synced(&lag, &af);
    service.run_once().expect("lag run");

    let removed = status_json(&service)["removed"].clone();
    assert_eq!(removed[0]["release"], "alpha@1.0.0");
    assert_eq!(removed[0]["reason"], "lag_removal");
}
