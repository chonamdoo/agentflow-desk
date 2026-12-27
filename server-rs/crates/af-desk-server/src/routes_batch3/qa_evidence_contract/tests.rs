use std::fs;
use std::path::Path;

use serde_json::{Value, json};

use super::{
    MAX_QA_ARTIFACTS_PER_RECORD, MAX_QA_TRANSITIONS_PER_RECORD, QaEvidenceListQuery,
    QaEvidenceRecord, is_iso_utc_timestamp, legacy_evidence_alias, parse_qa_evidence_list_query,
    parse_qa_evidence_submission, qa_evidence_list_response, qa_evidence_record_from_submission,
    read_stored_qa_evidence,
};

const LAYERS: [&str; 5] = [
    "release_build",
    "android_qa_observation",
    "static_preflight",
    "manual_verification",
    "store_decision",
];
const ACTOR: &str = "desktop_owner:local-human";
const PASS: &str = "observed_valid";

const OPTIONAL_IN_CONTRACT: [&str; 14] = [
    "/runId",
    "/externalManualHandoff",
    "/device",
    "/triage",
    "/transitions",
    "/staticPreflight",
    "/manualVerification",
    "/storeDecision",
    "/artifacts",
    "/unverifiedScopeNote",
    "/transitions/0/note",
    "/artifacts/0/frameCount",
    "/artifacts/0/durationSec",
    "/artifacts/0/fps",
];
const OPTIONAL_IN_STORED_RECORD: [&str; 4] = [
    "/transitions/0/note",
    "/artifacts/0/frameCount",
    "/artifacts/0/durationSec",
    "/artifacts/0/fps",
];
const NULL_DOES_NOT_DECIDE: [&str; 25] = [
    "/runId",
    "/triage",
    "/unverifiedScopeNote",
    "/build/versionName",
    "/build/producer",
    "/device/deviceSerialHash",
    "/device/screenWidthPx",
    "/device/screenHeightPx",
    "/triage/playTrack",
    "/triage/playReleaseStatus",
    "/triage/sentryRelease",
    "/manualVerification/targetBuildSha",
    "/manualVerification/targetBuildArtifactSha256",
    "/manualVerification/declarationVersion",
    "/manualVerification/deviceAlias",
    "android_qa_observation:/build/artifactSha256",
    "android_qa_observation:/build/versionCode",
    "static_preflight:/build/artifactSha256",
    "static_preflight:/build/versionCode",
    "manual_verification:/build/sourceCommitSha",
    "manual_verification:/build/artifactSha256",
    "manual_verification:/build/versionCode",
    "store_decision:/build/sourceCommitSha",
    "store_decision:/build/artifactSha256",
    "store_decision:/build/versionCode",
];
const FLIP_DOES_NOT_DECIDE: [&str; 4] = [
    "/externalManualHandoff",
    "/device/notificationsDisabled",
    "/triage/sentryOverriddenName",
    "/artifacts/0/humanExportApproved",
];

fn fixture() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../app/packages/contracts/test/fixtures/qa-evidence-strict-samples.json");
    serde_json::from_str(&fs::read_to_string(path).expect("read fixture")).expect("parse fixture")
}

fn sample(group: &str, layer: &str) -> Value {
    fixture()[group][layer].clone()
}

fn submit(payload: Value) -> Result<Value, String> {
    parse_qa_evidence_submission(payload)
        .and_then(|request| qa_evidence_record_from_submission(request, ACTOR))
        .map(|record| serde_json::to_value(record).expect("serialize record"))
        .map_err(|rejection| format!("{}: {}", rejection.code, rejection.message))
}

fn submitted_status(payload: Value) -> Option<String> {
    submit(payload).ok().map(|record| status_of(&record))
}

fn read(raw: &Value) -> Value {
    read_with(raw, &QaEvidenceListQuery::default())
}

fn read_with(raw: &Value, query: &QaEvidenceListQuery) -> Value {
    serde_json::to_value(read_stored_qa_evidence(raw, query)).expect("serialize record")
}

fn status_of(record: &Value) -> String {
    record["verdict"]["status"]
        .as_str()
        .expect("verdict status")
        .to_string()
}

fn key_paths(value: &Value) -> Vec<String> {
    fn walk(value: &Value, prefix: &str, out: &mut Vec<String>) {
        match value {
            Value::Object(map) => {
                for (key, child) in map {
                    let path = format!("{prefix}/{key}");
                    walk(child, &path, out);
                    out.push(path);
                }
            }
            Value::Array(items) => {
                for (index, child) in items.iter().enumerate() {
                    walk(child, &format!("{prefix}/{index}"), out);
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(value, "", &mut out);
    assert!(!out.is_empty());
    out
}

fn without(root: &Value, path: &str) -> Value {
    let mut changed = root.clone();
    let (parent, key) = path.rsplit_once('/').expect("path");
    changed
        .pointer_mut(parent)
        .and_then(Value::as_object_mut)
        .expect("parent object")
        .remove(key)
        .expect("existing key");
    changed
}

fn with(root: &Value, path: &str, value: Value) -> Value {
    let mut changed = root.clone();
    *changed.pointer_mut(path).expect("existing path") = value;
    changed
}

fn listed(list: &[&str], layer: &str, path: &str) -> bool {
    list.contains(&path) || list.contains(&format!("{layer}:{path}").as_str())
}

#[test]
fn every_valid_sample_passes_once_and_survives_a_reread() {
    for layer in LAYERS {
        let created = submit(sample("validSubmitSamples", layer)).expect(layer);
        assert_eq!(status_of(&created), PASS, "{layer}");
        assert_eq!(
            created["verdict"]["reasons"].as_array().map(Vec::len),
            Some(1),
            "{layer}"
        );
        for flag in ["isStoreApproval", "isAfRunDone", "isM6ObserveGate"] {
            assert_eq!(created["verdict"][flag], false, "{layer} {flag}");
        }
        assert_eq!(read(&created), created, "{layer} changed on reread");
        assert_eq!(
            status_of(&read(&sample("validRecordSamples", layer))),
            PASS,
            "{layer}"
        );
    }
}

#[test]
fn shared_fixture_cases_match_the_web_schema() {
    let fixture = fixture();
    for case in fixture["invalidSubmitCases"].as_array().expect("cases") {
        assert!(submit(case["payload"].clone()).is_err(), "{}", case["name"]);
    }
    for case in fixture["nonPassingValidSubmitCases"]
        .as_array()
        .expect("cases")
    {
        let record = submit(case["payload"].clone()).expect("parses");
        assert_eq!(
            record["verdict"]["status"], case["expectedStatus"],
            "{case}"
        );
        assert_eq!(
            record["verdict"]["blockingAndIncompleteCoexist"], case["expectedCoexist"],
            "{case}"
        );
    }
}

#[test]
fn removing_any_required_field_is_rejected_on_submit_and_never_passes_on_read() {
    for layer in LAYERS {
        let request = sample("validSubmitSamples", layer);
        let judged_payload = match layer {
            "android_qa_observation" => "/device",
            "static_preflight" => "/staticPreflight",
            "manual_verification" => "/manualVerification",
            "store_decision" => "/storeDecision",
            _ => "",
        };
        for path in key_paths(&request) {
            let result = submit(without(&request, &path));
            if !OPTIONAL_IN_CONTRACT.contains(&path.as_str()) {
                assert!(result.is_err(), "{layer} accepted a request without {path}");
                continue;
            }
            let passed = status_of(&result.expect("optional field")) == PASS;
            assert_eq!(passed, path != judged_payload, "{layer} without {path}");
        }
        let record = sample("validRecordSamples", layer);
        for path in key_paths(&record) {
            let status = status_of(&read(&without(&record, &path)));
            let expected = if OPTIONAL_IN_STORED_RECORD.contains(&path.as_str()) {
                PASS
            } else {
                "unverified_source"
            };
            assert_eq!(status, expected, "{layer} stored row without {path}");
        }
    }
}

#[test]
fn corrupting_any_field_is_rejected_on_submit_and_never_passes_on_read() {
    for layer in LAYERS {
        for (group, is_request) in [("validSubmitSamples", true), ("validRecordSamples", false)] {
            let valid = sample(group, layer);
            for path in key_paths(&valid) {
                let original = valid.pointer(&path).expect("path");
                let mut corrupted = vec![json!({ "wrong": "type" })];
                match original {
                    Value::String(text) => {
                        corrupted.push(json!(format!(" {text}")));
                        corrupted.push(json!(format!("{text}\u{202e}")));
                        corrupted.push(json!(""));
                    }
                    Value::Number(_) => {
                        corrupted.extend([json!(-1), json!(9_007_199_254_740_992_u64)]);
                    }
                    Value::Bool(_) => corrupted.push(json!("true")),
                    _ => {}
                }
                for bad in corrupted {
                    let changed = with(&valid, &path, bad.clone());
                    if is_request {
                        assert!(submit(changed).is_err(), "{layer} accepted {path}={bad}");
                    } else {
                        assert_eq!(
                            status_of(&read(&changed)),
                            "unverified_source",
                            "{layer} stored {path}={bad}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn every_nullable_boolean_and_zero_field_is_either_decisive_or_listed_as_neutral() {
    for layer in LAYERS {
        let request = sample("validSubmitSamples", layer);
        for path in key_paths(&request) {
            let original = request.pointer(&path).expect("path");
            let (changed, neutral) = match original {
                Value::Null => continue,
                Value::Bool(flag) => (json!(!flag), &FLIP_DOES_NOT_DECIDE[..]),
                Value::Number(n) if n.as_u64() == Some(0) => (json!(1), &[][..]),
                _ => (Value::Null, &NULL_DOES_NOT_DECIDE[..]),
            };
            let status = submitted_status(with(&request, &path, changed.clone()));
            assert_eq!(
                status.as_deref() == Some(PASS),
                listed(neutral, layer, &path),
                "{layer} {path}={changed} gave {status:?}"
            );
        }
    }
}

#[test]
fn unknown_keys_and_client_verdicts_are_rejected_at_every_level() {
    for layer in LAYERS {
        let request = sample("validSubmitSamples", layer);
        let mut objects = vec![String::new()];
        objects.extend(key_paths(&request));
        for path in objects {
            let mut changed = request.clone();
            let Some(object) = changed.pointer_mut(&path).and_then(Value::as_object_mut) else {
                continue;
            };
            object.insert(
                "verdict".to_string(),
                sample("validRecordSamples", layer)["verdict"].clone(),
            );
            assert!(submit(changed).is_err(), "{layer} accepted a key in {path}");
        }
    }
}

#[test]
fn verdict_table_covers_each_condition_with_its_own_status() {
    let cases = [
        (
            "release_build",
            "/build/platform",
            json!("unknown"),
            "build_unverified",
        ),
        (
            "release_build",
            "/build/buildVariant",
            json!("debug"),
            "build_unverified",
        ),
        (
            "release_build",
            "/build/buildVariant",
            json!("unknown"),
            "build_unverified",
        ),
        (
            "release_build",
            "/build/buildVariant",
            json!("internal_test"),
            PASS,
        ),
        (
            "release_build",
            "/build/sourceCommitSha",
            Value::Null,
            "build_unverified",
        ),
        (
            "release_build",
            "/build/artifactSha256",
            Value::Null,
            "build_unverified",
        ),
        (
            "release_build",
            "/build/versionCode",
            Value::Null,
            "build_unverified",
        ),
        (
            "android_qa_observation",
            "/device",
            Value::Null,
            "device_policy_rejected",
        ),
        (
            "android_qa_observation",
            "/device/dedicatedTestDevice",
            json!(false),
            "device_policy_rejected",
        ),
        (
            "android_qa_observation",
            "/device/dedicatedTestAccount",
            json!(false),
            "device_policy_rejected",
        ),
        (
            "android_qa_observation",
            "/device/preCaptureConsentRecorded",
            json!(false),
            "device_policy_rejected",
        ),
        (
            "android_qa_observation",
            "/build/platform",
            json!("ios"),
            "build_unverified",
        ),
        (
            "android_qa_observation",
            "/build/sourceCommitSha",
            Value::Null,
            "build_unverified",
        ),
        (
            "android_qa_observation",
            "/triage/accessStatus",
            json!("ambiguous_multiple_builds"),
            "build_unverified",
        ),
        (
            "android_qa_observation",
            "/triage/accessStatus",
            json!("unavailable"),
            "build_unverified",
        ),
        (
            "android_qa_observation",
            "/transitions/0/baselinePresent",
            json!(false),
            "not_comparable",
        ),
        (
            "android_qa_observation",
            "/transitions/0/candidateSerialHash",
            json!("0".repeat(64)),
            "not_comparable",
        ),
        (
            "android_qa_observation",
            "/transitions/0/baselineSerialHash",
            Value::Null,
            "not_comparable",
        ),
        (
            "android_qa_observation",
            "/transitions/0/candidateViewport",
            json!("1440x3120"),
            "not_comparable",
        ),
        (
            "android_qa_observation",
            "/transitions/0/candidateViewport",
            Value::Null,
            "not_comparable",
        ),
        (
            "android_qa_observation",
            "/transitions/0/uiNodesAvailable",
            json!(false),
            "human_play_required",
        ),
        (
            "android_qa_observation",
            "/transitions/0/conditionPreexistingTrue",
            json!(true),
            "transition_unconfirmed",
        ),
        (
            "android_qa_observation",
            "/transitions/0/actionSent",
            json!(false),
            "transition_unconfirmed",
        ),
        (
            "android_qa_observation",
            "/transitions/0/verificationMatched",
            json!(false),
            "transition_unconfirmed",
        ),
        (
            "android_qa_observation",
            "/transitions/0/observedBehaviorConfirmed",
            json!(false),
            "transition_unconfirmed",
        ),
        (
            "static_preflight",
            "/staticPreflight",
            Value::Null,
            "unverified_source",
        ),
        (
            "static_preflight",
            "/staticPreflight/invocationMode",
            json!("hook"),
            "unverified_source",
        ),
        (
            "static_preflight",
            "/staticPreflight/actualPlatform",
            json!("both"),
            PASS,
        ),
        (
            "static_preflight",
            "/staticPreflight/actualPlatform",
            json!("ios"),
            "blocked_or_incomplete",
        ),
        (
            "static_preflight",
            "/staticPreflight/actualPlatform",
            json!("web_only"),
            "blocked_or_incomplete",
        ),
        (
            "static_preflight",
            "/staticPreflight/actualPlatform",
            json!("unknown"),
            "blocked_or_incomplete",
        ),
        (
            "static_preflight",
            "/staticPreflight/expectedPlatform",
            json!("both"),
            "blocked_or_incomplete",
        ),
        (
            "static_preflight",
            "/staticPreflight/exitCode",
            json!(1),
            "blocked_or_incomplete",
        ),
        (
            "static_preflight",
            "/staticPreflight/exitCode",
            json!(2),
            "blocked_or_incomplete",
        ),
        (
            "static_preflight",
            "/staticPreflight/exitCode",
            json!(3),
            "blocked_or_incomplete",
        ),
        (
            "static_preflight",
            "/staticPreflight/blockingCount",
            json!(1),
            "blocked_or_incomplete",
        ),
        (
            "static_preflight",
            "/staticPreflight/highSeverityRemaining",
            json!(1),
            "blocked_or_incomplete",
        ),
        (
            "static_preflight",
            "/staticPreflight/uncheckedCount",
            json!(1),
            "blocked_or_incomplete",
        ),
        (
            "static_preflight",
            "/staticPreflight/exceptionCount",
            json!(1),
            "blocked_or_incomplete",
        ),
        (
            "static_preflight",
            "/staticPreflight/coverageComplete",
            json!(false),
            "blocked_or_incomplete",
        ),
        (
            "static_preflight",
            "/build/platform",
            json!("web"),
            "build_unverified",
        ),
        (
            "static_preflight",
            "/build/platform",
            json!("ios"),
            "build_unverified",
        ),
        (
            "static_preflight",
            "/build/sourceCommitSha",
            Value::Null,
            "build_unverified",
        ),
        (
            "manual_verification",
            "/manualVerification",
            Value::Null,
            "unverified_source",
        ),
        (
            "manual_verification",
            "/manualVerification/verifiedByHuman",
            json!(false),
            "unverified_source",
        ),
        (
            "manual_verification",
            "/manualVerification/webUrl",
            Value::Null,
            "unverified_source",
        ),
        (
            "store_decision",
            "/storeDecision",
            Value::Null,
            "user_reported_unverified",
        ),
        (
            "store_decision",
            "/storeDecision/attribution",
            json!("user_reported_unverified"),
            "user_reported_unverified",
        ),
        (
            "store_decision",
            "/storeDecision/officialNoticeRef",
            Value::Null,
            "user_reported_unverified",
        ),
        (
            "store_decision",
            "/storeDecision/noticeDate",
            Value::Null,
            "user_reported_unverified",
        ),
        (
            "store_decision",
            "/storeDecision/decision",
            json!("unknown"),
            "user_reported_unverified",
        ),
        (
            "store_decision",
            "/storeDecision/decision",
            json!("rejected"),
            PASS,
        ),
    ];
    for (layer, path, value, expected) in cases {
        let changed = with(&sample("validSubmitSamples", layer), path, value.clone());
        assert_eq!(
            submitted_status(changed).as_deref(),
            Some(expected),
            "{layer} {path}={value}"
        );
    }

    let mut no_target = sample("validSubmitSamples", "manual_verification");
    no_target["manualVerification"]["targetBuildSha"] = Value::Null;
    no_target["manualVerification"]["targetBuildArtifactSha256"] = Value::Null;
    assert_eq!(
        submitted_status(no_target).as_deref(),
        Some("build_unverified")
    );
}

#[test]
fn a_failing_later_step_decides_and_long_reasons_still_reread() {
    let mut request = sample("validSubmitSamples", "android_qa_observation");
    let mut step = request["transitions"][0].clone();
    request["transitions"] = json!([step.clone(), step.clone()]);
    request["transitions"][1]["verificationMatched"] = json!(false);
    assert_eq!(
        submitted_status(request.clone()).as_deref(),
        Some("transition_unconfirmed")
    );

    step["stepId"] = json!("s".repeat(128));
    step["conditionPreexistingTrue"] = json!(true);
    request["transitions"] = json!(vec![step.clone(); MAX_QA_TRANSITIONS_PER_RECORD]);
    let created = submit(request.clone()).expect("maximum steps");
    assert_eq!(status_of(&created), "transition_unconfirmed");
    assert_eq!(read(&created), created);

    request["transitions"] = json!(vec![step; MAX_QA_TRANSITIONS_PER_RECORD + 1]);
    assert!(submit(request).is_err());

    let mut many = sample("validSubmitSamples", "release_build");
    many["artifacts"] = json!(vec![
        many["artifacts"][0].clone();
        MAX_QA_ARTIFACTS_PER_RECORD + 1
    ]);
    assert!(submit(many).is_err());
}

#[test]
fn a_raw_device_serial_is_only_kept_as_a_hash() {
    let mut request = sample("validSubmitSamples", "android_qa_observation");
    request["device"]["deviceSerialHash"] = Value::Null;
    request["rawDeviceSerial"] = json!("SERIAL-12345");
    let created = submit(request).expect("raw serial accepted");
    assert_eq!(
        created["device"]["deviceSerialHash"],
        af_desk_db::write::sha256_lower_hex(b"SERIAL-12345")
    );
    assert!(!created.to_string().contains("SERIAL-12345"));
}

#[test]
fn a_new_build_or_declaration_supersedes_manual_evidence_only() {
    let manual = sample("validRecordSamples", "manual_verification");
    let current = manual["manualVerification"]["targetBuildSha"]
        .as_str()
        .expect("sha")
        .to_string();
    let other = "f".repeat(40);
    let status = |raw: &Value, query: &str| {
        let query = parse_qa_evidence_list_query(Some(query)).expect("query");
        status_of(&read_with(raw, &query))
    };
    assert_eq!(status(&manual, &format!("currentBuildSha={current}")), PASS);
    assert_eq!(status(&manual, "currentDeclarationVersion=2026-12"), PASS);
    for query in [
        format!("currentBuildSha={other}"),
        "currentDeclarationVersion=2027-01".to_string(),
    ] {
        assert_eq!(status(&manual, &query), "superseded_previous_build");
        let release = sample("validRecordSamples", "release_build");
        assert_eq!(status(&release, &query), PASS);
    }
    let unknown_target = with(&manual, "/manualVerification/targetBuildSha", Value::Null);
    assert_eq!(
        status(&unknown_target, &format!("currentBuildSha={current}")),
        "superseded_previous_build"
    );
}

#[test]
fn legacy_rows_are_listed_with_placeholders_and_never_evaluated() {
    let mut legacy = sample("validRecordSamples", "android_qa_observation");
    legacy["evidenceId"] = json!("../bad/id");
    legacy["submittedAt"] = json!("2026-11-02T03:04:05.678901+00:00");
    legacy["hostCli"] = json!("af-desk-server");
    legacy["device"] = json!("SERIAL-12345");
    legacy["unknownSecret"] = json!("must-not-leak");
    let mut unlisted = legacy["artifacts"][0].clone();
    unlisted["kind"] = json!("screenshot");
    legacy["artifacts"]
        .as_array_mut()
        .expect("artifacts")
        .push(unlisted);

    let shown = read(&legacy);
    assert_eq!(status_of(&shown), "unverified_source");
    assert_eq!(shown["evidenceId"], legacy_evidence_alias("../bad/id"));
    assert_eq!(shown["submittedAt"], "2026-11-02T03:04:05.678Z");
    assert_eq!(shown["hostCli"], "manual_external");
    assert_eq!(shown["layer"], "android_qa_observation");
    assert_eq!(shown["build"], legacy["build"]);
    assert_eq!(shown["device"], Value::Null);
    assert_eq!(shown["transitions"], json!([]));
    assert_eq!(shown["artifacts"].as_array().map(Vec::len), Some(1));
    assert_eq!(
        shown["verdict"]["reasons"].as_array().map(Vec::len),
        Some(2)
    );
    let text = shown.to_string();
    assert!(!text.contains("SERIAL-12345") && !text.contains("must-not-leak"));

    for raw in [json!({}), json!([]), json!({ "layer": "future_layer" })] {
        let shown = read(&raw);
        assert_eq!(status_of(&shown), "unverified_source", "{raw}");
        assert_eq!(shown["submittedAt"], "1970-01-01T00:00:00.000Z", "{raw}");
        assert_eq!(
            serde_json::from_value::<QaEvidenceRecord>(with(&shown, "/evidenceId", json!("qa-1")))
                .map(|_| ())
                .map_err(|err| err.to_string()),
            Ok(()),
            "{raw}"
        );
    }

    let valid = sample("validRecordSamples", "release_build");
    let list = qa_evidence_list_response(&[legacy, valid], &QaEvidenceListQuery::default());
    let list = serde_json::to_value(list).expect("serialize list");
    assert_eq!(status_of(&list["records"][0]), "unverified_source");
    assert_eq!(status_of(&list["records"][1]), PASS);
    assert_eq!(
        list["countsByLayer"],
        json!({
            "release_build": 1,
            "android_qa_observation": 1,
            "static_preflight": 0,
            "manual_verification": 0,
            "store_decision": 0
        })
    );
}

#[test]
fn seeded_random_corruption_never_passes() {
    let seed: u64 = 0x2473_e247_3a01_cafe;
    eprintln!("qa evidence mutation seed=0x{seed:016x}");
    let mut state = seed;
    let mut next = |bound: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        usize::try_from(state % bound as u64).expect("bounded")
    };
    for layer in LAYERS {
        for (group, optional) in [
            ("validSubmitSamples", &OPTIONAL_IN_CONTRACT[..]),
            ("validRecordSamples", &OPTIONAL_IN_STORED_RECORD[..]),
        ] {
            let valid = sample(group, layer);
            let paths = key_paths(&valid);
            for round in 0..400 {
                let mut changed = valid.clone();
                let mut log = Vec::new();
                for _ in 0..=next(3) {
                    let path = &paths[next(paths.len())];
                    if changed.pointer(path).is_none() {
                        continue;
                    }
                    if log.iter().any(|(earlier, _): &(String, &str)| {
                        earlier.starts_with(&format!("{path}/"))
                    }) {
                        continue;
                    }
                    if next(2) == 0 && !optional.contains(&path.as_str()) {
                        changed = without(&changed, path);
                        log.push((path.clone(), "removed"));
                    } else {
                        let garbage =
                            [json!({ "x": 1 }), json!([[]]), json!(-1.5), json!("\u{0} ")];
                        changed = with(&changed, path, garbage[next(garbage.len())].clone());
                        log.push((path.clone(), "corrupted"));
                    }
                }
                if log.is_empty() {
                    continue;
                }
                let status = if group == "validSubmitSamples" {
                    submitted_status(changed)
                } else {
                    Some(status_of(&read(&changed)))
                };
                assert_ne!(
                    status.as_deref(),
                    Some(PASS),
                    "seed=0x{seed:016x} {layer} {group} round={round} {log:?}"
                );
            }
        }
    }
}

#[test]
fn list_query_ignores_empty_filters_and_the_login_token_but_rejects_other_mistakes() {
    for bad in [
        "unknown=1",
        "token=abc&unknown=1",
        "unknown=",
        "layer=&layer=release_build",
        "layer=release",
        "layer=release_build&layer=static_preflight",
        "currentBuildSha=NOTHEX",
        "projectId=a/b",
        "currentDeclarationVersion=%20x",
    ] {
        assert!(parse_qa_evidence_list_query(Some(bad)).is_err(), "{bad}");
    }
    for good in [None, Some(""), Some("projectId=p-1&layer=store_decision")] {
        assert!(parse_qa_evidence_list_query(good).is_ok(), "{good:?}");
    }
    assert_eq!(
        parse_qa_evidence_list_query(Some(
            "token=abc&layer=&runId=&projectId=p-1&currentBuildSha=&currentDeclarationVersion="
        )),
        parse_qa_evidence_list_query(Some("projectId=p-1"))
    );
}

#[test]
fn a_manual_check_of_another_build_never_passes() {
    let request = sample("validSubmitSamples", "manual_verification");
    let record = sample("validRecordSamples", "manual_verification");
    for (path, other) in [
        ("/build/sourceCommitSha", "f".repeat(40)),
        ("/build/artifactSha256", "e".repeat(64)),
        ("/manualVerification/targetBuildSha", "f".repeat(40)),
        (
            "/manualVerification/targetBuildArtifactSha256",
            "e".repeat(64),
        ),
    ] {
        assert_eq!(
            submitted_status(with(&request, path, json!(other))).as_deref(),
            Some("build_unverified"),
            "{path}"
        );
        assert_eq!(
            status_of(&read(&with(&record, path, json!(other)))),
            "build_unverified",
            "stored {path}"
        );
    }
}

#[test]
fn a_manual_check_without_a_build_identifier_in_common_never_passes() {
    const COMMIT: [&str; 2] = [
        "/build/sourceCommitSha",
        "/manualVerification/targetBuildSha",
    ];
    const DIGEST: [&str; 2] = [
        "/build/artifactSha256",
        "/manualVerification/targetBuildArtifactSha256",
    ];
    let refused = Some("build_unverified");
    let request = sample("validSubmitSamples", "manual_verification");
    let record = sample("validRecordSamples", "manual_verification");
    for (missing, expected) in [
        (vec![COMMIT[0], DIGEST[1]], refused),
        (vec![DIGEST[0], COMMIT[1]], refused),
        (vec![COMMIT[0], DIGEST[0]], refused),
        (vec![COMMIT[0], DIGEST[0], DIGEST[1]], refused),
        (vec![COMMIT[0], COMMIT[1]], Some(PASS)),
        (vec![DIGEST[0], DIGEST[1]], Some(PASS)),
    ] {
        let without = |sample: &Value| {
            missing.iter().fold(sample.clone(), |value, path| {
                with(&value, path, Value::Null)
            })
        };
        assert_eq!(
            submitted_status(without(&request)).as_deref(),
            expected,
            "{missing:?}"
        );
        assert_eq!(
            Some(status_of(&read(&without(&record))).as_str()),
            expected,
            "stored {missing:?}"
        );
    }
}

#[test]
fn passwords_and_keys_in_notes_and_urls_are_refused_and_stored_ones_stay_hidden() {
    let fields = [
        ("android_qa_observation", "/transitions/0/note"),
        ("android_qa_observation", "/triage/sentryRelease"),
        ("manual_verification", "/manualVerification/summary"),
        ("manual_verification", "/unverifiedScopeNote"),
        ("store_decision", "/storeDecision/officialNoticeRef"),
    ];
    let github_key = format!("used gh{}_{}", "p", "A1b2C3d4E5f6".repeat(3));
    let secrets = [
        "reviewer password: hunter2-review",
        "demo pwd = hunter2-review",
        "Reviewer Password: hunter2-review verified on Pixel",
        "password: correcthorse opens the review account",
        "api_key=hunter2-review",
        "비밀번호: hunter2-review",
        "비밀번호＝hunter2-review",
        "심사 계정 비번 = hunter2-review",
        "암호：hunter2-review",
        github_key.as_str(),
    ];
    for (layer, path) in fields {
        let request = sample("validSubmitSamples", layer);
        let record = sample("validRecordSamples", layer);
        for secret in secrets {
            let error = submit(with(&request, path, json!(secret))).expect_err(secret);
            assert!(!error.contains(secret), "{path}: {error}");
            let shown = read(&with(&record, path, json!(secret)));
            assert_eq!(status_of(&shown), "unverified_source", "{path} {secret}");
            assert!(!shown.to_string().contains(secret), "{path} {secret}");
        }
        for safe in [
            "Reviewer password screen opens",
            "비밀번호 재설정 화면 확인",
            "Key flow: login, then delete account",
        ] {
            assert!(
                submit(with(&request, path, json!(safe))).is_ok(),
                "{path} {safe}"
            );
        }
    }

    let request = sample("validSubmitSamples", "manual_verification");
    let record = sample("validRecordSamples", "manual_verification");
    let path = "/manualVerification/webUrl";
    for url in [
        "https://reviewer:hunter2-review@example.com/delete",
        "https://reviewer@example.com/delete",
        "https://:hunter2-review@example.com/delete",
        "https://reviewer:pa<ss@example.com/delete",
        "https://reviewer:pa>ss@example.com/delete",
        "https://reviewer:pa\"ss@example.com/delete",
        "https://reviewer:pa`ss@example.com/delete",
        "https://user<1@example.com/delete",
        "https://:pa<ss@example.com/delete",
        "https://example.com/delete?access_token=hunter2-review",
    ] {
        assert!(submit(with(&request, path, json!(url))).is_err(), "{url}");
        assert!(
            !read(&with(&record, path, json!(url)))
                .to_string()
                .contains(url)
        );
    }
    for url in [
        "https://example.com/delete?lang=ko",
        "http://example.com/@account/delete",
    ] {
        assert_eq!(
            submitted_status(with(&request, path, json!(url))).as_deref(),
            Some(PASS),
            "{url}"
        );
    }
}

#[test]
fn timestamps_match_the_web_rule() {
    for good in [
        "2026-12-22T04:31:00Z",
        "2026-12-22T04:31:00.1Z",
        "2024-02-29T23:59:59.999Z",
    ] {
        assert!(is_iso_utc_timestamp(good), "{good}");
    }
    for bad in [
        "2026-12-22T04:31:00+00:00",
        "2026-12-22T04:31:00.1234Z",
        "2026-12-22T04:31:00.Z",
        "2026-12-22 04:31:00Z",
        "2026-12-22t04:31:00Z",
        "2026-02-30T04:31:00Z",
        "2026-12-22T24:00:00Z",
        "2026-12-22T04:31:60Z",
        "0099-12-22T04:31:00Z",
    ] {
        assert!(!is_iso_utc_timestamp(bad), "{bad}");
    }
}

#[test]
fn unsafe_artifact_paths_and_digests_keep_their_specific_codes() {
    let request = sample("validSubmitSamples", "release_build");
    for path in [
        "/etc/passwd.txt",
        "../../etc/passwd.txt",
        "a/./b.txt",
        "a//b.txt",
        "a\\b.txt",
        "c:/b.txt",
        "shots/CON.txt",
        "shots/com1.txt",
        "shots/PROGRA~1.txt",
        ".git/b.txt",
        ".Agent-Flow/b.txt",
        "shots/b.png",
    ] {
        let error = submit(with(&request, "/artifacts/0/relativePath", json!(path)))
            .expect_err("unsafe path");
        assert!(error.starts_with("invalid_path: "), "{path}: {error}");
    }
    for digest in [Value::Null, json!("C".repeat(64)), json!(7)] {
        let error =
            submit(with(&request, "/artifacts/0/sha256", digest)).expect_err("invalid digest");
        assert!(error.starts_with("artifact_unverified: "), "{error}");
    }
}
