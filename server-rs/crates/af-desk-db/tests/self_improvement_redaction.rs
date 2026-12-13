use std::path::PathBuf;

use af_desk_db::DeskDb;
use af_redact::inspect_text_clean;
use serde_json::json;

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

#[test]
fn c11_preserves_original_whitespace_and_redacts_multiline_secrets_before_normalization() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");

    let spaced = "Step 1: run   tests\n  Step 2: avoid Bearer topSecretToken999999\n\tStep 3: check   clippy";
    let saved = db
        .upsert_self_improvement_lesson("proj-ws", spaced, Some("review\t#1"))
        .expect("upsert spaced lesson");
    let text = saved["text"].as_str().expect("text");
    assert_eq!(
        text,
        "Step 1: run   tests\n  Step 2: avoid Bearer [REDACTED]\n\tStep 3: check   clippy"
    );
    assert_eq!(saved["sourceRef"].as_str(), Some("review\t#1"));
    assert!(inspect_text_clean(text).is_ok());

    let netrc = "Never commit netrc:\nmachine api.example.com\n  login deploy_bot_user\n  password netrc_secret_pass_99";
    let netrc_saved = db
        .upsert_self_improvement_lesson("proj-ws", netrc, None)
        .expect("upsert netrc lesson");
    let netrc_text = netrc_saved["text"].as_str().expect("text");
    assert!(!netrc_text.contains("deploy_bot_user"));
    assert!(!netrc_text.contains("netrc_secret_pass_99"));
    assert_eq!(
        netrc_text,
        "Never commit netrc:\nmachine api.example.com\n  login [REDACTED]\n  password [REDACTED]"
    );
    assert!(inspect_text_clean(netrc_text).is_ok());

    let multiline_kv = "authorization: header_secret_value_42\nKeep retry budget at 3";
    let kv_saved = db
        .upsert_self_improvement_lesson("proj-ws", multiline_kv, None)
        .expect("upsert kv lesson");
    let kv_text = kv_saved["text"].as_str().expect("text");
    assert!(!kv_text.contains("header_secret_value_42"));
    assert_eq!(kv_text, "authorization: [REDACTED]\nKeep retry budget at 3");
    assert!(inspect_text_clean(kv_text).is_ok());
}

#[test]
fn redacts_unclosed_pem_netrc_kv_bearer_and_prefix_tokens_via_af_redact_ssot() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");

    let cases: &[(&str, &[&str], &str)] = &[
        (
            "Key leaked: -----BEGIN PRIVATE KEY----- MIIEvQIBADANBgkqhkiG9",
            &["MIIEvQIBADANBgkqhkiG9", "BEGIN PRIVATE KEY"],
            "Key leaked: [REDACTED]",
        ),
        (
            "Dump:\n-----BEGIN RSA PRIVATE KEY-----\nMIIEpAIBAAKCAQEA123456\nabcdef987654",
            &[
                "MIIEpAIBAAKCAQEA123456",
                "abcdef987654",
                "BEGIN RSA PRIVATE KEY",
            ],
            "Dump:\n[REDACTED]",
        ),
        (
            "Before\n-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjE=\n-----END OPENSSH PRIVATE KEY-----\nAfter safe note",
            &["b3BlbnNzaC1rZXktdjE=", "OPENSSH PRIVATE KEY"],
            "Before\n[REDACTED]\nAfter safe note",
        ),
        (
            "default login bot_acct password p",
            &["bot_acct", "password p"],
            "default login [REDACTED] password [REDACTED]",
        ),
        (
            "Auth Bearer\u{00A0}nbSpaceSecret9999 failed",
            &["nbSpaceSecret9999"],
            "Auth Bearer\u{00A0}[REDACTED] failed",
        ),
        (
            "Numeric opaque sk-1234567890123456 leaked",
            &["sk-1234567890123456"],
            "Numeric opaque [REDACTED] leaked",
        ),
        (
            "Tokens ghp_1234567890abcdef123456 xoxe-1234567890abcdef xoxb-1234567890abcdef",
            &[
                "ghp_1234567890abcdef123456",
                "xoxe-1234567890abcdef",
                "xoxb-1234567890abcdef",
            ],
            "Tokens [REDACTED] [REDACTED] [REDACTED]",
        ),
        (
            "Cloud AIzaSyFakeKey1234567890 AKIAIOSFODNN7EXAMPLE glpat-1234567890abcdef",
            &[
                "AIzaSyFakeKey1234567890",
                "AKIAIOSFODNN7EXAMPLE",
                "glpat-1234567890abcdef",
            ],
            "Cloud [REDACTED] [REDACTED] [REDACTED]",
        ),
        (
            "Registry npm_AbCdEf1234567890 pypi-AgEIcHlwaS5vcmc1234",
            &["npm_AbCdEf1234567890", "pypi-AgEIcHlwaS5vcmc1234"],
            "Registry [REDACTED] [REDACTED]",
        ),
        (
            "JWT eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c seen",
            &[
                "eyJhbGciOiJIUzI1NiJ9",
                "SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c",
            ],
            "JWT [REDACTED] seen",
        ),
    ];

    for (idx, (input, forbidden, expected)) in cases.iter().enumerate() {
        let project = format!("proj-ssot-{idx}");
        let saved = db
            .upsert_self_improvement_lesson(&project, input, None)
            .expect("upsert secret lesson");
        let text = saved["text"].as_str().expect("text");
        for leak in *forbidden {
            assert!(
                !text.contains(leak),
                "case {idx} leaked '{leak}' in '{text}'"
            );
        }
        assert_eq!(text, *expected, "case {idx} mismatch");
        assert!(
            inspect_text_clean(text).is_ok(),
            "case {idx} output failed inspect_text_clean: {text}"
        );
    }
}

#[test]
fn proposal_payload_and_update_redact_nested_sensitive_keys_while_preserving_multiline_prose() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");

    let upserted = db
        .upsert_self_improvement_proposals(
            "proj-prop-sec",
            &[json!({
                "proposalId": "prop_nested_sec",
                "kind": "lx_experience_draft",
                "deviceClass": "B",
                "proposalStatus": "proposed",
                "provenance": "ledger",
                "cue": "Line 1: check config\n  Line 2: client_secret=rawClientSecret999",
                "lesson": "Keep PEM out:\n-----BEGIN PRIVATE KEY-----\nMIIEvQIBADANBgkqhkiG9",
                "evidence": [
                    "machine git.example.com\n  login svc_user\n  password netrc_pass_abc"
                ],
                "removeWhen": "After rotation",
                "modelObserved": "model-a",
                "nested": {
                    "password": "rawObjectPasswordVal",
                    "api_key": "rawObjectApiKeyVal",
                    "PWD": "/Users/dev/project",
                    "input_tokens": 1200
                }
            })],
        )
        .expect("upsert proposal");

    let item = &upserted[0];
    assert_eq!(
        item["cue"],
        "Line 1: check config\n  Line 2: client_secret=[REDACTED]"
    );
    assert_eq!(item["lesson"], "Keep PEM out:\n[REDACTED]");
    assert_eq!(
        item["evidence"],
        json!(["machine git.example.com\n  login [REDACTED]\n  password [REDACTED]"])
    );
    assert_eq!(item["payload"]["nested"]["password"], "[REDACTED]");
    assert_eq!(item["payload"]["nested"]["api_key"], "[REDACTED]");
    assert_eq!(item["payload"]["nested"]["PWD"], "/Users/dev/project");
    assert_eq!(item["payload"]["nested"]["input_tokens"], 1200);

    let encoded = serde_json::to_string(item).expect("serialize");
    for secret in [
        "rawClientSecret999",
        "MIIEvQIBADANBgkqhkiG9",
        "svc_user",
        "netrc_pass_abc",
        "rawObjectPasswordVal",
        "rawObjectApiKeyVal",
    ] {
        assert!(!encoded.contains(secret), "proposal leaked '{secret}'");
    }
    assert!(inspect_text_clean(&encoded).is_ok());

    let updated = db
        .update_self_improvement_proposal(
            "proj-prop-sec",
            "prop_nested_sec",
            &af_desk_db::self_improvement::ProposalAuditUpdate {
                lesson: Some("Updated:\n  Avoid Bearer updatedSecretToken999"),
                remove_when: Some(
                    "Retire after:\n  machine repo.example\n  password netrc_update_secret",
                ),
                ..Default::default()
            },
        )
        .expect("update proposal");
    assert_eq!(updated["lesson"], "Updated:\n  Avoid Bearer [REDACTED]");
    assert_eq!(
        updated["removeWhen"],
        "Retire after:\n  machine repo.example\n  password [REDACTED]"
    );
    let updated_encoded = serde_json::to_string(&updated).expect("serialize updated");
    assert!(!updated_encoded.contains("updatedSecretToken999"));
    assert!(!updated_encoded.contains("netrc_update_secret"));
    assert!(inspect_text_clean(&updated_encoded).is_ok());
}

#[test]
fn benign_prose_metrics_and_path_env_vars_stay_unmasked() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");

    let benign_lesson = "Checklist:\n  1. Track latency_ms=42 pass_rate=98.5% rework_rounds=2\n  2. Run from PWD=/Users/dev/repo (OLDPWD=/tmp/prev)\n  3. Inspect https://docs.example.com/guide?page=2   carefully";
    let saved = db
        .upsert_self_improvement_lesson("proj-benign", benign_lesson, Some("metrics-review"))
        .expect("upsert benign lesson");
    let text = saved["text"].as_str().expect("text");
    assert_eq!(text, benign_lesson);
    assert!(!text.contains("[REDACTED]"));

    let proposals = db
        .upsert_self_improvement_proposals(
            "proj-benign",
            &[json!({
                "proposalId": "prop_benign",
                "kind": "lx_experience_draft",
                "deviceClass": "B",
                "proposalStatus": "proposed",
                "provenance": "ledger",
                "cue": "When latency_ms=850 exceeds budget across 5 runs",
                "lesson": benign_lesson,
                "evidence": ["3 runs in PWD=/Users/dev/repo with 0 failures"],
                "removeWhen": "5 clean runs with rework_rounds=0 regressions",
                "modelObserved": "model-a",
                "metrics": {
                    "input_tokens": 1200,
                    "output_tokens": 340,
                    "max_tokens": 4096
                }
            })],
        )
        .expect("upsert benign proposal");
    assert_eq!(
        proposals[0]["cue"],
        "When latency_ms=850 exceeds budget across 5 runs"
    );
    assert_eq!(proposals[0]["lesson"], benign_lesson);
    assert_eq!(
        proposals[0]["evidence"],
        json!(["3 runs in PWD=/Users/dev/repo with 0 failures"])
    );
    assert_eq!(
        proposals[0]["removeWhen"],
        "5 clean runs with rework_rounds=0 regressions"
    );
    assert_eq!(proposals[0]["payload"]["metrics"]["input_tokens"], 1200);
    assert_eq!(proposals[0]["payload"]["metrics"]["output_tokens"], 340);
    assert_eq!(proposals[0]["payload"]["metrics"]["max_tokens"], 4096);
}

#[test]
fn self_improvement_source_has_no_duplicate_secret_tables_or_scanners() {
    let src = include_str!("../src/self_improvement.rs");
    let prod = src.split("#[cfg(test)]").next().unwrap_or(src);

    for forbidden_symbol in [
        "SECRET_TOKEN_PREFIXES",
        "SECRET_KEY_NAMES",
        "redact_lesson_secrets",
        "redact_key_value_token",
        "looks_like_secret_token",
        "redact_sensitive_text_untruncated",
    ] {
        assert!(
            !src.contains(forbidden_symbol),
            "self_improvement.rs must not contain removed symbol '{forbidden_symbol}'"
        );
    }

    let prefix_parts: &[(&str, &str)] = &[
        ("sk", "-"),
        ("sk-ant", "-"),
        ("sk-proj", "-"),
        ("ghp", "_"),
        ("gho", "_"),
        ("ghu", "_"),
        ("ghs", "_"),
        ("ghr", "_"),
        ("github_pat", "_"),
        ("glpat", "-"),
        ("xoxb", "-"),
        ("xoxp", "-"),
        ("xoxa", "-"),
        ("xoxr", "-"),
        ("xoxe", "-"),
        ("AK", "IA"),
        ("AS", "IA"),
        ("AI", "za"),
        ("ak", "ia"),
        ("as", "ia"),
        ("ai", "za"),
        ("npm", "_"),
        ("pypi", "-"),
        ("ey", "j"),
        ("-----BEG", "IN"),
        ("-----BEG", "IN "),
    ];
    for (a, b) in prefix_parts {
        let quoted = format!("\"{a}{b}\"");
        assert!(
            !src.contains(&quoted),
            "self_improvement.rs must not contain duplicate prefix literal {quoted}"
        );
    }

    assert!(
        prod.contains("redact_spans"),
        "self_improvement.rs production code must delegate to af_redact::redact_spans"
    );
    let sanitize_section = prod
        .split("fn sanitize_bounded_text")
        .nth(1)
        .and_then(|rest| rest.split("fn redact_sensitive_payload_value").next())
        .expect("sanitize_bounded_text body");
    assert!(
        !sanitize_section.contains("split_whitespace"),
        "sanitize_bounded_text must not collapse whitespace with split_whitespace"
    );
}
