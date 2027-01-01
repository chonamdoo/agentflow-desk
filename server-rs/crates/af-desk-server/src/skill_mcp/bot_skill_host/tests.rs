use super::*;

fn pin() -> Pin {
    Pin {
        source: "reviewed",
        name: "write-for-work".into(),
        version: None,
        size: 4,
        digest: sha256_lower_hex(b"test"),
        files: vec![],
    }
}

fn replay(replies: Vec<Value>) -> Client<Vec<u8>, std::io::Cursor<Vec<u8>>> {
    let mut bytes = Vec::new();
    for (i, mut reply) in replies.into_iter().enumerate() {
        reply["id"] = json!(i + 1);
        reply["jsonrpc"] = json!("2.0");
        bytes.extend(serde_json::to_vec(&reply).unwrap());
        bytes.push(b'\n');
    }
    Client {
        input: Vec::new(),
        output: BufReader::new(std::io::Cursor::new(bytes)),
        id: 0,
        modern: true,
        server_kind: None,
    }
}

#[tokio::test]
async fn reads_verified_body_only_after_discovery_and_selection() {
    let uri = "skill://run/write-for-work/SKILL.md";
    let entry = json!({"uri":uri,"frontmatter":{"name":pin().name},"resources":[{"uri":uri,"size":4,"digest":format!("sha256:{}",pin().digest)}]});
    for (body, expected) in [("test", Some("test")), ("fake", None), ("test!", None)] {
        let mut client = replay(vec![
            json!({"result":{"resultType":"complete","supportedVersions":[BETA_PROTOCOL_VERSION],"capabilities":{"resources":{},"extensions":{SKILLS_EXTENSION_KEY:{}}}}}),
            json!({"result":{"resultType":"complete","skills":[],"nextCursor":"next"}}),
            json!({"result":{"resultType":"complete","skills":[entry]}}),
            json!({"result":{"resultType":"complete","skill":entry}}),
            json!({"result":{"resultType":"complete","contents":[{"uri":uri,"text":body}]}}),
        ]);
        let native = client.discover().await.unwrap();
        assert!(native);
        assert_eq!(client.id, 1);
        assert_eq!(
            client
                .read_skill(&pin(), &[], native)
                .await
                .ok()
                .map(|s| s.body)
                .as_deref(),
            expected
        );
        let calls = String::from_utf8(client.input)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(calls[2]["params"]["cursor"], "next");
        assert_eq!(calls[3]["method"], "skills/get");
        assert_eq!(calls[4]["method"], "resources/read");
        assert_eq!(calls[4]["params"]["uri"], uri);
    }
}

#[tokio::test]
async fn tool_fallback_requires_discovery_and_verified_body() {
    for (body, expected) in [("test", Some("test")), ("fake", None)] {
        let mut client = replay(vec![
            json!({"error":{"code":-32601}}),
            json!({"result":{"protocolVersion":"2025-11-25","capabilities":{"tools":{}}}}),
            json!({"result":{"tools":[{"name":"skills_get"}]}}),
            json!({"result":{"content":[{"type":"text","text":body}]}}),
        ]);
        let native = client.discover().await.unwrap();
        assert!(!native);
        assert_eq!(
            client
                .read_skill(&pin(), &[], native)
                .await
                .ok()
                .map(|s| s.body)
                .as_deref(),
            expected
        );
        let calls = String::from_utf8(client.input)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .collect::<Vec<_>>();
        assert!(
            calls
                .iter()
                .any(|c| c["method"] == "notifications/initialized")
        );
        let tool_call = calls
            .iter()
            .find(|c| c["method"] == "tools/call")
            .expect("tools/call");
        assert_eq!(tool_call["params"]["name"], "skills_get");
        assert_eq!(
            tool_call["params"]["arguments"],
            json!({"id": "write-for-work"})
        );
    }
    let mut client = replay(vec![json!({"error":{"code":-32603}})]);
    assert!(client.discover().await.is_none());
    assert_eq!(client.id, 1);
}

fn requested(text: &str, name: &str) -> bool {
    let pins = [Pin {
        name: name.into(),
        ..pin()
    }];
    !selected_pins(text, &pins, &[name.into()]).is_empty()
}

#[test]
fn explicit_pins_take_priority_over_topic_matches() {
    let pins = [
        pin(),
        Pin {
            name: "tdd".into(),
            ..pin()
        },
    ];
    let names = ["write-for-work".into(), "tdd".into()];
    let query = "tdd 스킬 적용해 줘. 보고서 초안 검토";
    let found = selected_pins(query, &pins, &names);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].name, "tdd");
    assert!(selected_pins(query, &pins, &names[..1]).is_empty());
    assert!(selected_pins("/skill unknown 보고서 초안 검토", &pins, &names).is_empty());
}

#[test]
fn writing_requests_load_only_named_skills() {
    for (query, expected) in [
        ("안녕", [false, false]),
        ("업무 메일을 다듬어 줘", [false, false]),
        ("테이블 칼럼을 바꿔 줘", [false, false]),
        ("메일 서버 설정 검토", [false, false]),
        ("에세이 원고 퇴고", [false, false]),
        ("보고서와 소설을 다듬어 줘", [false, false]),
        ("write-for-work 버전이 뭐야?", [false, false]),
        ("edit-manuscript 적용해 줘", [false, true]),
    ] {
        assert_eq!(
            ["write-for-work", "edit-manuscript"].map(|name| requested(query, name)),
            expected,
            "{query}"
        );
    }
    for phrase in ["스킬 없이", "스킬없이", "스킬  없이", "스킬\t없이"] {
        let names = ["write-for-work", "edit-manuscript"];
        let request = format!("{phrase} 메일 초안 써 줘");
        assert!(opted_out(&selection_query(&request), &names), "{request}");
        let named = format!("write-for-work {request}");
        assert!(!opted_out(&named, &names), "{named}");
        assert!(declines_named_skill(&named, names[0]));
        assert!(!declines_named_skill(&named, names[1]));
        let example = format!("메일 초안 써 줘\n> {request}\n```\n{request}\n```");
        assert!(!opted_out(&selection_query(&example), &names));
    }
    assert!(opted_out("Draft an email without skills", &[]));
    assert!(requested("/skill example", "example"));
    assert!(!requested("/skill example other", "other"));
    assert!(!requested(
        &selection_query("설명해 줘\n> 에세이 원고 퇴고\n[Room Turn Budget]\n메일 작성"),
        "edit-manuscript"
    ));
    assert!(!opted_out(&selection_query("메일 작성\n> 스킬 없이"), &[]));
}

#[cfg(target_os = "macos")]
#[test]
fn sandbox_reads_only_its_own_catalog() {
    use super::super::{MaterializedSkillInput, materialize_manifest_session};
    use crate::providers::{SkillTransport, agy_sandbox_profile::*};
    use std::fs;
    let leader = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    fs::create_dir(&leader).unwrap();
    let session = || {
        materialize_manifest_session(
            &leader,
            std::path::Path::new("/bin/cat"),
            SkillTransport::SandboxedStdio,
            &[MaterializedSkillInput {
                reviewed: true,
                name: "write-for-work".into(),
                version: None,
                description: "sample".into(),
                mandatory: false,
                skill_md_bytes: b"test".to_vec(),
                companion_files: vec![],
            }],
            String::new(),
        )
        .unwrap()
    };
    let own = session();
    let other = session();
    let inputs = AgyPmSandboxTurnInputs {
        skill_mcp_args: own.attachment.args.clone(),
        ..Default::default()
    };
    let policy = collect_default_read_policy_for(
        &leader,
        Some(&inputs),
        None,
        &[("HOME".into(), leader.display().to_string())],
        None,
        false,
        &[],
    )
    .unwrap();
    let profile = build_seatbelt_profile(&AgyPmSandboxConfig {
        leader_tmp_dir: leader.clone(),
        workspace_root: None,
        denied_read_paths: policy.denied_read_paths,
        allowed_read_subpaths: policy.allowed_read_subpaths,
        denied_loopback_ports: vec![],
        network_policy: AgyPmNetworkPolicy::StrictLoopbackOnly {
            allowed_loopback_ports: vec![],
        },
    })
    .unwrap();
    let probe = |binary: &str, path: &std::path::Path| {
        std::process::Command::new(MACOS_SANDBOX_EXEC_BIN)
            .args(["-p", &profile, binary])
            .arg(path)
            .output()
            .unwrap()
            .status
            .success()
    };
    assert!(probe("/bin/cat", &own.manifest_path));
    assert!(probe("/bin/ls", own.temp_dir.parent().unwrap()));
    assert!(!probe("/bin/cat", &other.manifest_path));
    let link = own.temp_dir.join("escape");
    std::os::unix::fs::symlink(&other.manifest_path, &link).unwrap();
    assert!(!probe("/bin/cat", &link));
    fs::remove_dir_all(leader).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn failed_host_load_does_not_drop_native_catalog_or_record_a_success() {
    use super::super::{MaterializedSkillInput, materialize_manifest_session};
    let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    let prompt = "/skill write-for-work";
    for (transport, native) in [(SkillTransport::Stdio, true), (SkillTransport::Host, false)] {
        let active = materialize_manifest_session(
            &root,
            std::path::Path::new("/usr/bin/false"),
            transport,
            &[MaterializedSkillInput {
                reviewed: true,
                name: "write-for-work".into(),
                version: None,
                description: "sample".into(),
                mandatory: false,
                skill_md_bytes: b"NEVER_INJECT".to_vec(),
                companion_files: vec![],
            }],
            "catalog".into(),
        )
        .unwrap();
        let mut ctx = BotSkillContext {
            prompt: prompt.into(),
            ..Default::default()
        };
        ctx.attach(active, BotTurnContext::Direct, prompt).await;
        assert_eq!(ctx.attachment().is_some(), native);
        assert!(ctx.events.is_empty());
        assert!(ctx.prompt.contains("could not verify"));
        assert!(!ctx.prompt.contains("NEVER_INJECT"));
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn every_active_release_is_addressable_without_matching_a_neighbor() {
    let active = af_skill_bundle::registry::reviewed_releases()
        .unwrap()
        .iter()
        .filter(|item| !item.release.revoked && !item.release.purged)
        .map(|item| item.id.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    assert!(!active.is_empty());
    let pins = active
        .iter()
        .map(|name| Pin {
            name: (*name).into(),
            ..pin()
        })
        .collect::<Vec<_>>();
    let reviewed = pins.iter().map(|p| p.name.clone()).collect::<Vec<_>>();
    for &name in &active {
        for input in [
            format!("/skill {name}"),
            format!("{name} 스킬을 적용해 줘"),
            format!("Use the {name} skill"),
        ] {
            let query = selection_query(&input);
            let found = selected_pins(&query, &pins, &reviewed)
                .into_iter()
                .map(|p| p.name.as_str())
                .collect::<Vec<_>>();
            assert_eq!(found, [name], "{input}");
        }
        assert!(selected_pins(&format!("{name} 버전이 뭐야?"), &pins, &reviewed).is_empty());
    }
}

#[test]
fn explicit_decline_is_not_overridden_by_topic_words() {
    for query in [
        "Do not use write-for-work. Draft an email.",
        "Never load the write-for-work skill",
        "write-for-work는 사용하지 말고 메일 초안을 써 줘",
        "without using `write-for-work`",
    ] {
        assert!(declines_named_skill(
            &selection_query(query),
            "write-for-work"
        ));
    }
    assert!(!declines_named_skill("do not use qa-summary", "qa"));
    assert!(!declines_named_skill(
        "use write-for-work",
        "write-for-work"
    ));
}

#[test]
fn explicit_request_requires_intent_and_a_complete_name() {
    for query in [
        "tdd 스킬 적용해 줘",
        "tdd 스킬 사용해 줘",
        "tdd를 적용해 줘",
        "apply tdd",
    ] {
        assert!(requested(query, "tdd"), "{query}");
    }
    for query in [
        "tdd 스킬 적용 방법 알려줘",
        "tdd-helper 사용해 줘",
        "tdd 스킬 사용하지 마",
        "never use tdd",
        "how to use tdd",
        "how do i use tdd",
        "tdd 스킬 사용해도 돼?",
        "tdd 스킬 불러오지 마",
        "do not use tdd",
        "tdd와 관련된 사용법을 알려줘",
        "tdd 버전 확인 후 qa 스킬 적용해 줘",
    ] {
        assert!(!requested(query, "tdd"), "{query}");
    }
    assert!(!requested("qa-summary 스킬 적용해 줘", "qa"));
}

#[cfg(unix)]
#[tokio::test]
async fn default_host_skill_transport_delivers_verified_references_and_rejects_tamper() {
    use super::super::{MaterializedSkillInput, materialize_manifest_session};
    use std::os::unix::fs::PermissionsExt;

    let root = std::env::temp_dir().join(format!(
        "af-host-skill-refs-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(&root).expect("create root");
    let skill_body = "verified skill body";
    let ref_rel = "references/general.md";
    let ref_body = "verified general reference";
    let write_fake_mcp = |name: &str, served_ref: &str| {
        let script = root.join(name);
        let content = format!(
            "#!/bin/sh\nwhile IFS= read -r line; do\n  case \"$line\" in\n    *'\"method\":\"server/discover\"'*) printf '{{\"jsonrpc\":\"2.0\",\"id\":1,\"error\":{{\"code\":-32601}}}}\\n' ;;\n    *'\"method\":\"initialize\"'*) printf '{{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{{\"protocolVersion\":\"2025-11-25\",\"capabilities\":{{\"tools\":{{}}}}}}}}\\n' ;;\n    *'\"method\":\"tools/list\"'*) printf '{{\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{{\"tools\":[{{\"name\":\"skills_get\"}}]}}}}\\n' ;;\n    *'\"method\":\"tools/call\"'*) printf '{{\"jsonrpc\":\"2.0\",\"id\":4,\"result\":{{\"content\":[{{\"type\":\"text\",\"text\":\"{skill_body}\"}}]}}}}\\n' ;;\n    *'\"method\":\"resources/read\"'*) printf '{{\"jsonrpc\":\"2.0\",\"id\":5,\"result\":{{\"contents\":[{{\"uri\":\"skill://codebase-gardener/{ref_rel}\",\"text\":\"{served_ref}\"}}]}}}}\\n' ;;\n  esac\ndone\n"
        );
        std::fs::write(&script, content).expect("write script");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
            .expect("chmod script");
        script
    };

    let make_session = |bin: &std::path::Path| {
        materialize_manifest_session(
            &root,
            bin,
            SkillTransport::Host,
            &[MaterializedSkillInput {
                reviewed: true,
                name: "codebase-gardener".into(),
                version: None,
                description: "sample".into(),
                mandatory: false,
                skill_md_bytes: skill_body.as_bytes().to_vec(),
                companion_files: vec![(ref_rel.to_string(), ref_body.as_bytes().to_vec())],
            }],
            "catalog".into(),
        )
        .expect("materialize session")
    };

    let ok_bin = write_fake_mcp("fake-mcp-ref-ok.sh", ref_body);
    let mut ok_ctx = BotSkillContext {
        prompt: "codebase-gardener 스킬 적용해 줘".into(),
        ..Default::default()
    };
    ok_ctx
        .attach(
            make_session(&ok_bin),
            BotTurnContext::Direct,
            "codebase-gardener 스킬 적용해 줘",
        )
        .await;
    assert!(
        ok_ctx
            .prompt
            .contains("<loaded-skill name=\"codebase-gardener\">")
    );
    assert!(ok_ctx.prompt.contains(
        "<loaded-skill-reference name=\"codebase-gardener\" rel=\"references/general.md\">"
    ));
    assert!(ok_ctx.prompt.contains(ref_body));
    assert!(ok_ctx.events.is_empty());

    let bad_bin = write_fake_mcp("fake-mcp-ref-tamper.sh", "TAMPERED_REF_BODY");
    let mut bad_ctx = BotSkillContext {
        prompt: "codebase-gardener 스킬 적용해 줘".into(),
        ..Default::default()
    };
    bad_ctx
        .attach(
            make_session(&bad_bin),
            BotTurnContext::Direct,
            "codebase-gardener 스킬 적용해 줘",
        )
        .await;
    assert!(bad_ctx.events.is_empty());
    assert!(bad_ctx.prompt.contains("could not verify"));
    assert!(!bad_ctx.prompt.contains("TAMPERED_REF_BODY"));

    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn native_sep2640_loads_and_verifies_companion_references() {
    let ref_rel = "references/general.md";
    let ref_body = "ref!";
    let ref_digest = sha256_lower_hex(ref_body.as_bytes());
    let skill_uri = "skill://run/write-for-work/SKILL.md";
    let ref_uri = "skill://run/write-for-work/references/general.md";
    let pin = Pin {
        source: "reviewed",
        name: "write-for-work".into(),
        version: Some("1.0.0".into()),
        size: 4,
        digest: sha256_lower_hex(b"test"),
        files: vec![PinFile {
            rel: ref_rel.into(),
            size: ref_body.len() as u64,
            digest: ref_digest.clone(),
        }],
    };
    let entry = json!({
        "uri": skill_uri,
        "frontmatter": {"name": pin.name},
        "resources": [
            {"uri": skill_uri, "size": 4, "digest": format!("sha256:{}", pin.digest)},
            {"uri": ref_uri, "size": 4, "digest": format!("sha256:{ref_digest}")}
        ]
    });
    let mut ok_client = replay(vec![
        json!({"result":{"resultType":"complete","supportedVersions":[BETA_PROTOCOL_VERSION],"capabilities":{"resources":{},"extensions":{SKILLS_EXTENSION_KEY:{}}}}}),
        json!({"result":{"resultType":"complete","skills":[entry]}}),
        json!({"result":{"resultType":"complete","skill":entry}}),
        json!({"result":{"resultType":"complete","contents":[{"uri":skill_uri,"text":"test"}]}}),
        json!({"result":{"resultType":"complete","contents":[{"uri":ref_uri,"text":ref_body}]}}),
    ]);
    assert!(ok_client.discover().await.unwrap());
    let refs: Vec<&PinFile> = pin.files.iter().collect();
    let loaded = ok_client
        .read_skill(&pin, &refs, true)
        .await
        .expect("loaded");
    assert_eq!(loaded.body, "test");
    assert_eq!(
        loaded.references,
        vec![(ref_rel.to_string(), ref_body.to_string())]
    );

    let mut bad_client = replay(vec![
        json!({"result":{"resultType":"complete","supportedVersions":[BETA_PROTOCOL_VERSION],"capabilities":{"resources":{},"extensions":{SKILLS_EXTENSION_KEY:{}}}}}),
        json!({"result":{"resultType":"complete","skills":[entry]}}),
        json!({"result":{"resultType":"complete","skill":entry}}),
        json!({"result":{"resultType":"complete","contents":[{"uri":skill_uri,"text":"test"}]}}),
        json!({"result":{"resultType":"complete","contents":[{"uri":ref_uri,"text":"FAKE"}]}}),
    ]);
    assert!(bad_client.discover().await.unwrap());
    assert!(bad_client.read_skill(&pin, &refs, true).await.is_err());
}

#[cfg(unix)]
#[tokio::test]
async fn oversized_references_do_not_block_skill_body_and_fitting_refs_stay_verified() {
    use super::super::{MaterializedSkillInput, materialize_manifest_session};
    use std::os::unix::fs::PermissionsExt;

    let budget = af_skill_bundle::auto_resolve::DEFAULT_AUTO_SKILLS_BYTE_BUDGET as u64;
    let body_len = 22 * 1024;
    let skill_body = "B".repeat(body_len);
    let fit_rel = "references/fitting.md";
    let fit_body = "verified fitting reference";
    let big_rel = "references/oversized.md";
    let big_body = "X".repeat(180 * 1024);

    let oversized_body_pin = Pin {
        source: "reviewed",
        name: "too-big-body".into(),
        version: None,
        size: budget + 1,
        digest: sha256_lower_hex(b""),
        files: vec![],
    };
    assert!(plan_ref_loads(&[&oversized_body_pin], budget).is_none());

    let root = std::env::temp_dir().join(format!(
        "af-host-large-refs-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(&root).expect("create root");

    let write_fake_mcp = |name: &str, served_fit: &str| {
        let script = root.join(name);
        let call_reply = root.join(format!("{name}.call.json"));
        let ref_reply = root.join(format!("{name}.ref.json"));
        std::fs::write(
            &call_reply,
            format!(
                "{}\n",
                json!({
                    "jsonrpc": "2.0",
                    "id": 4,
                    "result": {
                        "content": [{"type": "text", "text": skill_body}]
                    }
                })
            ),
        )
        .expect("write call reply");
        std::fs::write(
            &ref_reply,
            format!(
                "{}\n",
                json!({
                    "jsonrpc": "2.0",
                    "id": 5,
                    "result": {
                        "contents": [{
                            "uri": format!("skill://security-audit/{fit_rel}"),
                            "text": served_fit
                        }]
                    }
                })
            ),
        )
        .expect("write ref reply");
        let content = format!(
            "#!/bin/sh\nwhile IFS= read -r line; do\n  case \"$line\" in\n    *'\"method\":\"server/discover\"'*) printf '{{\"jsonrpc\":\"2.0\",\"id\":1,\"error\":{{\"code\":-32601}}}}\\n' ;;\n    *'\"method\":\"initialize\"'*) printf '{{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{{\"protocolVersion\":\"2025-11-25\",\"capabilities\":{{\"tools\":{{}}}}}}}}\\n' ;;\n    *'\"method\":\"tools/list\"'*) printf '{{\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{{\"tools\":[{{\"name\":\"skills_get\"}}]}}}}\\n' ;;\n    *'\"method\":\"tools/call\"'*) cat '{}' ;;\n    *'{big_rel}'*) exit 9 ;;\n    *'{fit_rel}'*) cat '{}' ;;\n  esac\ndone\n",
            call_reply.display(),
            ref_reply.display()
        );
        std::fs::write(&script, content).expect("write script");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
            .expect("chmod script");
        script
    };

    let make_session = |bin: &std::path::Path| {
        materialize_manifest_session(
            &root,
            bin,
            SkillTransport::Host,
            &[MaterializedSkillInput {
                reviewed: true,
                name: "security-audit".into(),
                version: None,
                description: "sample".into(),
                mandatory: false,
                skill_md_bytes: skill_body.as_bytes().to_vec(),
                companion_files: vec![
                    (big_rel.to_string(), big_body.as_bytes().to_vec()),
                    (fit_rel.to_string(), fit_body.as_bytes().to_vec()),
                ],
            }],
            "catalog".into(),
        )
        .expect("materialize session")
    };

    let ok_bin = write_fake_mcp("fake-large-ok.sh", fit_body);
    let mut ok_ctx = BotSkillContext {
        prompt: "security-audit 스킬 적용해 줘".into(),
        ..Default::default()
    };
    ok_ctx
        .attach(
            make_session(&ok_bin),
            BotTurnContext::Direct,
            "security-audit 스킬 적용해 줘",
        )
        .await;
    assert!(
        ok_ctx
            .prompt
            .contains("<loaded-skill name=\"security-audit\">")
    );
    assert!(ok_ctx.prompt.contains(&skill_body));
    assert!(ok_ctx.prompt.contains(
        "<loaded-skill-reference name=\"security-audit\" rel=\"references/fitting.md\">"
    ));
    assert!(ok_ctx.prompt.contains(fit_body));
    assert!(!ok_ctx.prompt.contains(big_rel));
    assert!(ok_ctx.events.is_empty());

    let bad_bin = write_fake_mcp("fake-large-tamper.sh", "TAMPERED_FITTING_REF");
    let mut bad_ctx = BotSkillContext {
        prompt: "security-audit 스킬 적용해 줘".into(),
        ..Default::default()
    };
    bad_ctx
        .attach(
            make_session(&bad_bin),
            BotTurnContext::Direct,
            "security-audit 스킬 적용해 줘",
        )
        .await;
    assert!(bad_ctx.events.is_empty());
    assert!(bad_ctx.prompt.contains("could not verify"));
    assert!(!bad_ctx.prompt.contains("TAMPERED_FITTING_REF"));

    let _ = std::fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[tokio::test]
async fn default_host_skill_transport_delivers_verified_body_without_model_event_and_rejects_tamper()
 {
    use super::super::{MaterializedSkillInput, materialize_manifest_session};
    use std::os::unix::fs::PermissionsExt;

    let root = std::env::temp_dir().join(format!(
        "af-n02-host-skill-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(&root).expect("create root");
    let verified_body = "verified host skill body";
    let write_fake_mcp = |name: &str, served_text: &str| {
        let script = root.join(name);
        let content = format!(
            "#!/bin/sh\nwhile IFS= read -r line; do\n  case \"$line\" in\n    *'\"method\":\"server/discover\"'*) printf '{{\"jsonrpc\":\"2.0\",\"id\":1,\"error\":{{\"code\":-32601}}}}\\n' ;;\n    *'\"method\":\"initialize\"'*) printf '{{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{{\"protocolVersion\":\"2025-11-25\",\"capabilities\":{{\"tools\":{{}}}}}}}}\\n' ;;\n    *'\"method\":\"tools/list\"'*) printf '{{\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{{\"tools\":[{{\"name\":\"skills_get\"}}]}}}}\\n' ;;\n    *'\"method\":\"tools/call\"'*) printf '{{\"jsonrpc\":\"2.0\",\"id\":4,\"result\":{{\"content\":[{{\"type\":\"text\",\"text\":\"{served_text}\"}}]}}}}\\n' ;;\n  esac\ndone\n"
        );
        std::fs::write(&script, content).expect("write script");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
            .expect("chmod script");
        script
    };

    let ok_bin = write_fake_mcp("fake-mcp-ok.sh", verified_body);
    let ok_session = materialize_manifest_session(
        &root,
        &ok_bin,
        SkillTransport::Host,
        &[MaterializedSkillInput {
            reviewed: true,
            name: "write-for-work".into(),
            version: None,
            description: "sample".into(),
            mandatory: false,
            skill_md_bytes: verified_body.as_bytes().to_vec(),
            companion_files: vec![],
        }],
        "catalog".into(),
    )
    .expect("materialize ok session");
    let mut ok_ctx = BotSkillContext {
        prompt: "/skill write-for-work".into(),
        ..Default::default()
    };
    ok_ctx
        .attach(ok_session, BotTurnContext::Direct, "/skill write-for-work")
        .await;
    assert!(ok_ctx.attachment().is_none());
    assert!(
        ok_ctx
            .prompt
            .contains("<loaded-skill name=\"write-for-work\">")
    );
    assert!(ok_ctx.prompt.contains(verified_body));
    assert!(ok_ctx.events.is_empty());

    let bad_bin = write_fake_mcp("fake-mcp-tamper.sh", "TAMPERED_HOST_BODY");
    let bad_session = materialize_manifest_session(
        &root,
        &bad_bin,
        SkillTransport::Host,
        &[MaterializedSkillInput {
            reviewed: true,
            name: "write-for-work".into(),
            version: None,
            description: "sample".into(),
            mandatory: false,
            skill_md_bytes: verified_body.as_bytes().to_vec(),
            companion_files: vec![],
        }],
        "catalog".into(),
    )
    .expect("materialize bad session");
    let mut bad_ctx = BotSkillContext {
        prompt: "/skill write-for-work".into(),
        ..Default::default()
    };
    bad_ctx
        .attach(bad_session, BotTurnContext::Direct, "/skill write-for-work")
        .await;
    assert!(bad_ctx.attachment().is_none());
    assert!(bad_ctx.events.is_empty());
    assert!(bad_ctx.prompt.contains("could not verify"));
    assert!(!bad_ctx.prompt.contains("TAMPERED_HOST_BODY"));

    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn gardener_skill_filter_blocks_coding_refs_on_doc_phase() {
    use crate::providers::improvement_scope::{
        CODING_REFERENCES, GENERAL_DOC_REFERENCES, GardenerSkillFilter,
    };

    let doc_filter = GardenerSkillFilter {
        allowed_refs: GENERAL_DOC_REFERENCES,
        allow_legacy_v1: false,
        block_skill: false,
    };
    assert!(doc_filter.allows_ref("references/general.md"));
    assert!(doc_filter.allows_ref("references/report-template.md"));
    assert!(!doc_filter.allows_ref("references/coding.md"));
    assert!(!doc_filter.allows_ref("references/theo-10.md"));

    let blocked = GardenerSkillFilter {
        allowed_refs: GENERAL_DOC_REFERENCES,
        allow_legacy_v1: false,
        block_skill: true,
    };
    assert!(!blocked.allows_ref("references/general.md"));

    let code_filter = GardenerSkillFilter {
        allowed_refs: CODING_REFERENCES,
        allow_legacy_v1: true,
        block_skill: false,
    };
    assert!(code_filter.allows_ref("references/coding.md"));
    assert!(code_filter.allows_ref("references/theo-10.md"));
    assert!(code_filter.allows_ref("references/general.md"));
}

#[tokio::test]
async fn capability_negotiation_requires_object_extension_and_resources() {
    for caps in [
        json!({"tools":{}}),
        json!({"tools":{},"extensions":{SKILLS_EXTENSION_KEY:true},"resources":{}}),
        json!({"tools":{},"extensions":{SKILLS_EXTENSION_KEY:{}}}),
    ] {
        let mut client = replay(vec![
            json!({"error":{"code":-32601}}),
            json!({"result":{"protocolVersion":"2025-11-25","capabilities":caps}}),
            json!({"result":{"tools":[{"name":"skills_get"}]}}),
        ]);
        assert_eq!(client.discover().await, Some(false));
    }

    let mut no_tools_no_ext = replay(vec![
        json!({"error":{"code":-32601}}),
        json!({"result":{"protocolVersion":"2025-11-25","capabilities":{"extensions":{SKILLS_EXTENSION_KEY:{}}}}}),
    ]);
    assert_eq!(no_tools_no_ext.discover().await, None);
}

#[tokio::test]
async fn read_skill_decodes_distribution_payload_and_fails_closed_without_fallback() {
    let ref_rel = "references/general.md";
    let ref_body = "ref!";
    let ref_digest = sha256_lower_hex(ref_body.as_bytes());
    let pin = Pin {
        source: "reviewed",
        name: "write-for-work".into(),
        version: Some("1.0.0".into()),
        size: 4,
        digest: sha256_lower_hex(b"test"),
        files: vec![PinFile {
            rel: ref_rel.into(),
            size: ref_body.len() as u64,
            digest: ref_digest.clone(),
        }],
    };
    let refs: Vec<&PinFile> = pin.files.iter().collect();
    let ok_reply = json!({
        "result": {
            "isError": false,
            "content": [{"type": "text", "text": "ignored summary"}],
            "structuredContent": {
                "resultType": "inline",
                "skill": {
                    "id": "write-for-work",
                    "version": "1.0.0",
                    "files": [
                        {"relPath": "SKILL.md", "text": "test", "bytes": 4, "digest": format!("sha256:{}", pin.digest)},
                        {"relPath": ref_rel, "text": ref_body, "bytes": 4, "digest": format!("sha256:{ref_digest}")}
                    ]
                }
            }
        }
    });
    let mut client = replay(vec![
        json!({"error":{"code":-32601}}),
        json!({"result":{"protocolVersion":"2025-11-25","serverInfo":{"name":"desk-skills"},"capabilities":{"tools":{}}}}),
        json!({"result":{"tools":[{"name":"skills_get"}]}}),
        ok_reply,
    ]);
    assert_eq!(client.discover().await, Some(false));
    assert_eq!(client.server_kind, Some(SkillGetServerKind::Distribution));
    let loaded = client
        .read_skill(&pin, &refs, false)
        .await
        .expect("distribution ok");
    assert_eq!(loaded.body, "test");
    assert_eq!(
        loaded.references,
        vec![(ref_rel.to_string(), ref_body.to_string())]
    );
    let calls = String::from_utf8(client.input)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect::<Vec<_>>();
    let sent = calls
        .iter()
        .find(|c| c["method"] == "tools/call")
        .expect("tools/call");
    assert_eq!(sent["params"]["arguments"], json!({"id": "write-for-work"}));

    let missing_meta_with_raw_text = json!({
        "result": {
            "isError": false,
            "content": [{"type": "text", "text": "test"}],
            "structuredContent": {
                "resultType": "inline",
                "skill": {
                    "id": "write-for-work",
                    "files": [
                        {"relPath": "SKILL.md", "text": "test", "bytes": 4, "digest": format!("sha256:{}", pin.digest)}
                    ]
                }
            }
        }
    });
    let mut bad_client = replay(vec![
        json!({"error":{"code":-32601}}),
        json!({"result":{"protocolVersion":"2025-11-25","serverInfo":{"name":"desk-skills"},"capabilities":{"tools":{}}}}),
        json!({"result":{"tools":[{"name":"skills_get"}]}}),
        missing_meta_with_raw_text,
    ]);
    assert_eq!(bad_client.discover().await, Some(false));
    assert!(bad_client.read_skill(&pin, &refs, false).await.is_err());

    let desk_skills_missing_structured_content = json!({
        "result": {
            "isError": false,
            "content": [{"type": "text", "text": "test"}]
        }
    });
    let mut dist_no_sc_client = replay(vec![
        json!({"error":{"code":-32601}}),
        json!({"result":{"protocolVersion":"2025-11-25","serverInfo":{"name":"desk-skills"},"capabilities":{"tools":{}}}}),
        json!({"result":{"tools":[{"name":"skills_get"}]}}),
        desk_skills_missing_structured_content,
    ]);
    assert_eq!(dist_no_sc_client.discover().await, Some(false));
    assert_eq!(
        dist_no_sc_client.server_kind,
        Some(SkillGetServerKind::Distribution)
    );
    assert!(
        dist_no_sc_client
            .read_skill(&pin, &[], false)
            .await
            .is_err()
    );

    let bad_sha_execution = json!({
        "result": {
            "isError": false,
            "content": [{"type": "text", "text": "test"}],
            "sha256": "0".repeat(64)
        }
    });
    let mut bad_exec_client = replay(vec![
        json!({"error":{"code":-32601}}),
        json!({"result":{"protocolVersion":"2025-11-25","serverInfo":{"name":"af-skill-mcp"},"capabilities":{"tools":{}}}}),
        json!({"result":{"tools":[{"name":"skills_get"}]}}),
        bad_sha_execution,
    ]);
    assert_eq!(bad_exec_client.discover().await, Some(false));
    assert_eq!(
        bad_exec_client.server_kind,
        Some(SkillGetServerKind::Execution)
    );
    assert!(bad_exec_client.read_skill(&pin, &[], false).await.is_err());

    let mut undiscovered_client = replay(vec![json!({
        "result": {
            "isError": false,
            "content": [{"type": "text", "text": "test"}]
        }
    })]);
    undiscovered_client.modern = false;
    assert!(
        undiscovered_client
            .read_skill(&pin, &[], false)
            .await
            .is_err()
    );
}

#[cfg(unix)]
#[tokio::test]
async fn bot_skill_context_blocks_no_tools_without_attaching_mcp() {
    use std::os::unix::fs::PermissionsExt;

    let root = std::env::temp_dir().join(format!("af-bot-no-tools-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).expect("create root");
    let db = std::sync::Arc::new(
        af_desk_db::DeskDb::open(&root.join("desk.db"), None).expect("open db"),
    );
    let bot = db
        .create_bot(&json!({
            "botId": "bot-no-tools",
            "title": "QA Bot",
            "role": "custom",
            "provider": "claude",
            "autonomyLevel": 0,
            "instructionsMd": "# Bot",
        }))
        .expect("create bot");
    let bot_id = bot["botId"].as_str().expect("botId");
    let release = af_skill_bundle::registry::find_reviewed_release("qa-summary", "1.0.0")
        .expect("registry")
        .expect("qa-summary@1.0.0");
    let skill_body = std::str::from_utf8(release.raw_skill_md).expect("utf8");
    db.install_bot_skill_release(
        bot_id,
        &root.join("bots"),
        "qa-summary",
        "1.0.0",
        &release.release.tree.sha256,
    )
    .expect("install qa-summary");

    let call_reply = root.join("call-reply.json");
    std::fs::write(
        &call_reply,
        format!(
            "{}\n",
            json!({
                "jsonrpc": "2.0",
                "id": 4,
                "result": {
                    "isError": false,
                    "content": [{"type": "text", "text": skill_body}]
                }
            })
        ),
    )
    .expect("write call reply");
    let fake_af = root.join("fake-af");
    let script = format!(
        "#!/bin/sh\nif [ \"$1\" = \"skill\" ] && [ \"$2\" = \"mcp\" ] && [ \"$3\" = \"--help\" ]; then\n  echo '--pin-manifest'\n  exit 0\nfi\nwhile IFS= read -r line; do\n  case \"$line\" in\n    *'\"method\":\"server/discover\"'*) printf '{{\"jsonrpc\":\"2.0\",\"id\":1,\"error\":{{\"code\":-32601}}}}\\n' ;;\n    *'\"method\":\"initialize\"'*) printf '{{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{{\"protocolVersion\":\"2025-11-25\",\"serverInfo\":{{\"name\":\"af-skill-mcp\"}},\"capabilities\":{{\"tools\":{{}}}}}}}}\\n' ;;\n    *'\"method\":\"tools/list\"'*) printf '{{\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{{\"tools\":[{{\"name\":\"skills_get\"}}]}}}}\\n' ;;\n    *'\"method\":\"tools/call\"'*) cat '{}' ;;\n  esac\ndone\n",
        call_reply.display()
    );
    std::fs::write(&fake_af, script).expect("write fake af");
    std::fs::set_permissions(&fake_af, std::fs::Permissions::from_mode(0o755))
        .expect("chmod fake af");
    std::fs::write(
        root.join("tools.lock.json"),
        json!({"schema": 1, "af": {"path": fake_af}}).to_string(),
    )
    .expect("write tools.lock.json");

    let allowed_ctx = BotSkillContext::prepare(
        std::sync::Arc::clone(&db),
        root.clone(),
        bot_id,
        Some(SkillTransport::Stdio),
        ResolvedPermission::for_bot(crate::cli_turn_types::ToolProfile::ReadOnlyExplorer),
        BotTurnContext::Direct,
        ("/skill qa-summary", "/skill qa-summary"),
    )
    .await;
    assert!(allowed_ctx.attachment().is_some());
    assert!(allowed_ctx.events.is_empty());
    assert!(
        allowed_ctx
            .prompt
            .contains("<loaded-skill name=\"qa-summary\">")
    );
    assert!(allowed_ctx.prompt.contains(skill_body));

    let blocked_ctx = BotSkillContext::prepare(
        db,
        root.clone(),
        bot_id,
        Some(SkillTransport::Stdio),
        ResolvedPermission::for_bot(crate::cli_turn_types::ToolProfile::NoTools),
        BotTurnContext::Direct,
        ("/skill qa-summary", "/skill qa-summary"),
    )
    .await;
    assert!(blocked_ctx.attachment().is_none());
    assert!(blocked_ctx.events.is_empty());
    assert_eq!(blocked_ctx.prompt, "/skill qa-summary");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn wire_contract_verifies_qa_summary_lock_and_rejects_fabricated_metadata() {
    use super::super::wire_contract::{
        SkillVerifyError, decode_skills_get_response, require_full_metadata,
    };

    let release = af_skill_bundle::registry::find_reviewed_release("qa-summary", "1.0.0")
        .expect("registry")
        .expect("qa-summary@1.0.0");
    let text = std::str::from_utf8(release.raw_skill_md).expect("utf8");
    let expected_sha = "71be67d1972f1e344e8ed802190d03f58fb9640a1d594d1a06df5bb293973382";
    assert_eq!(text.len(), 1494);
    assert_eq!(sha256_lower_hex(text.as_bytes()), expected_sha);

    let expected = ExpectedSkillRelease {
        id: "qa-summary".into(),
        version: Some("1.0.0".into()),
        files: vec![ExpectedSkillFile {
            rel_path: "SKILL.md".into(),
            bytes: 1494,
            sha256: expected_sha.into(),
        }],
    };

    let dist_ok = json!({
        "isError": false,
        "content": [{"type": "text", "text": "{}"}],
        "structuredContent": {
            "resultType": "inline",
            "skill": {
                "id": "qa-summary",
                "version": "1.0.0",
                "files": [{
                    "relPath": "SKILL.md",
                    "text": text,
                    "bytes": 1494,
                    "digest": format!("sha256:{expected_sha}")
                }]
            }
        }
    });
    let verified_dist =
        verify_skills_get_response(SkillGetServerKind::Distribution, &dist_ok, &expected)
            .expect("distribution verified");
    assert!(require_full_metadata(&verified_dist).is_ok());
    assert_eq!(verified_dist.reported_id.as_deref(), Some("qa-summary"));
    assert_eq!(verified_dist.reported_version.as_deref(), Some("1.0.0"));

    let exec_text_only = json!({
        "isError": false,
        "content": [{"type": "text", "text": text}]
    });
    let verified_exec =
        verify_skills_get_response(SkillGetServerKind::Execution, &exec_text_only, &expected)
            .expect("execution text verified");
    assert_eq!(verified_exec.reported_id, None);
    assert_eq!(verified_exec.reported_version, None);
    assert_eq!(verified_exec.reported_rel_path, None);
    assert!(matches!(
        require_full_metadata(&verified_exec),
        Err(SkillVerifyError::MissingMetadata(_))
    ));
    assert!(matches!(
        decode_skills_get_response(SkillGetServerKind::Distribution, &exec_text_only),
        Err(SkillVerifyError::MissingMetadata(_))
    ));

    let mut wrong_id = dist_ok.clone();
    wrong_id["structuredContent"]["skill"]["id"] = json!("other-skill");
    assert!(matches!(
        verify_skills_get_response(SkillGetServerKind::Distribution, &wrong_id, &expected),
        Err(SkillVerifyError::IdMismatch { .. })
    ));

    let mut wrong_ver = dist_ok.clone();
    wrong_ver["structuredContent"]["skill"]["version"] = json!("9.9.9");
    assert!(matches!(
        verify_skills_get_response(SkillGetServerKind::Distribution, &wrong_ver, &expected),
        Err(SkillVerifyError::VersionMismatch { .. })
    ));

    let mut tampered_byte = dist_ok.clone();
    tampered_byte["structuredContent"]["skill"]["files"][0]["text"] = json!(format!("{text}\n"));
    assert!(matches!(
        verify_skills_get_response(SkillGetServerKind::Distribution, &tampered_byte, &expected),
        Err(SkillVerifyError::ByteLengthMismatch { .. })
    ));

    let mut same_len_tamper = text.to_owned();
    let last = same_len_tamper.pop().unwrap();
    same_len_tamper.push(if last == '\n' { ' ' } else { '\n' });
    let exec_same_len_tamper = json!({
        "isError": false,
        "content": [{"type": "text", "text": same_len_tamper}]
    });
    assert!(matches!(
        verify_skills_get_response(
            SkillGetServerKind::Execution,
            &exec_same_len_tamper,
            &expected
        ),
        Err(SkillVerifyError::DigestMismatch { .. })
    ));

    let mut missing_file = dist_ok.clone();
    missing_file["structuredContent"]["skill"]["files"][0]["relPath"] = json!("OTHER.md");
    assert!(matches!(
        verify_skills_get_response(SkillGetServerKind::Distribution, &missing_file, &expected),
        Err(SkillVerifyError::MissingFile { .. })
    ));

    let empty_expected = ExpectedSkillRelease {
        id: "qa-summary".into(),
        version: Some("1.0.0".into()),
        files: vec![],
    };
    assert!(matches!(
        verify_skills_get_response(SkillGetServerKind::Distribution, &dist_ok, &empty_expected),
        Err(SkillVerifyError::MissingMetadata(_))
    ));

    let exec_full_meta = json!({
        "isError": false,
        "content": [{"type": "text", "text": text}],
        "structuredContent": {
            "id": "qa-summary",
            "version": "1.0.0",
            "relPath": "SKILL.md",
            "bytes": 1494,
            "sha256": expected_sha
        }
    });
    let verified_exec_full =
        verify_skills_get_response(SkillGetServerKind::Execution, &exec_full_meta, &expected)
            .expect("execution full meta verified");
    assert_eq!(verified_exec_full.files[0].reported_bytes, Some(1494));
    assert_eq!(
        verified_exec_full.files[0].reported_sha256.as_deref(),
        Some(expected_sha)
    );
    assert!(require_full_metadata(&verified_exec_full).is_ok());

    let mut exec_missing_bytes = exec_full_meta.clone();
    exec_missing_bytes["structuredContent"]
        .as_object_mut()
        .unwrap()
        .remove("bytes");
    let verified_missing_bytes = verify_skills_get_response(
        SkillGetServerKind::Execution,
        &exec_missing_bytes,
        &expected,
    )
    .expect("local byte verification still passes");
    assert_eq!(verified_missing_bytes.files[0].bytes, 1494);
    assert_eq!(verified_missing_bytes.files[0].reported_bytes, None);
    assert!(matches!(
        require_full_metadata(&verified_missing_bytes),
        Err(SkillVerifyError::MissingMetadata("missing reported bytes"))
    ));

    let mut exec_missing_sha = exec_full_meta.clone();
    exec_missing_sha["structuredContent"]
        .as_object_mut()
        .unwrap()
        .remove("sha256");
    let verified_missing_sha =
        verify_skills_get_response(SkillGetServerKind::Execution, &exec_missing_sha, &expected)
            .expect("local digest verification still passes");
    assert_eq!(verified_missing_sha.files[0].sha256, expected_sha);
    assert_eq!(verified_missing_sha.files[0].reported_sha256, None);
    assert!(matches!(
        require_full_metadata(&verified_missing_sha),
        Err(SkillVerifyError::MissingMetadata("missing reported sha256"))
    ));

    let exec_null_sc = json!({
        "isError": false,
        "content": [{"type": "text", "text": text}],
        "structuredContent": Value::Null
    });
    assert!(decode_skills_get_response(SkillGetServerKind::Execution, &exec_null_sc).is_ok());
    for invalid_sc in [json!("bad"), json!([1, 2]), json!(42), json!(true)] {
        let bad = json!({
            "isError": false,
            "content": [{"type": "text", "text": text}],
            "structuredContent": invalid_sc
        });
        assert!(matches!(
            decode_skills_get_response(SkillGetServerKind::Execution, &bad),
            Err(SkillVerifyError::InvalidResponse(
                "execution structuredContent must be an object"
            ))
        ));
    }
}

#[tokio::test]
async fn discover_blocks_duplicate_native_and_tools_exposure_per_session() {
    let mut both = replay(vec![json!({
        "result": {
            "resultType": "complete",
            "supportedVersions": [BETA_PROTOCOL_VERSION],
            "capabilities": {
                "resources": {},
                "tools": {},
                "extensions": { SKILLS_EXTENSION_KEY: {} }
            }
        }
    })]);
    assert_eq!(both.discover().await, Some(true));
    assert_eq!(both.id, 1);

    let mut standard = replay(vec![
        json!({"error": {"code": -32601}}),
        json!({"result": {"protocolVersion": "2025-11-25", "capabilities": {"tools": {}}}}),
        json!({"result": {"tools": [{"name": "skills_get"}]}}),
    ]);
    assert_eq!(standard.discover().await, Some(false));
    let sent: Vec<Value> = String::from_utf8(standard.input)
        .expect("utf8")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).expect("json"))
        .collect();
    assert!(sent.iter().any(|req| req["method"] == "tools/list"));
    assert!(
        !sent
            .iter()
            .any(|req| matches!(req["method"].as_str(), Some("skills/list" | "skills/get")))
    );
}

#[test]
fn session_pins_record_source_version_and_digest_and_block_unreviewed_selection() {
    let unreviewed = Pin {
        source: "bot_pin",
        name: "write-for-work".into(),
        version: None,
        size: 4,
        digest: sha256_lower_hex(b"test"),
        files: vec![],
    };
    assert!(
        selected_pins(
            "/skill write-for-work",
            &[unreviewed],
            &["write-for-work".into()]
        )
        .is_empty()
    );

    let reviewed = Pin {
        source: "reviewed",
        name: "write-for-work".into(),
        version: Some("1.0.0".into()),
        size: 4,
        digest: sha256_lower_hex(b"test"),
        files: vec![],
    };
    assert_eq!(
        selected_pins(
            "/skill write-for-work",
            &[reviewed],
            &["write-for-work".into()]
        )
        .len(),
        1
    );
}

#[cfg(unix)]
fn seed_reviewed_release_pin(
    db: &af_desk_db::DeskDb,
    root: &std::path::Path,
    bot_id: &str,
    rel: &af_skill_bundle::registry::ReviewedRelease,
) {
    use af_desk_db::rusqlite::params;

    let skill_dir = root.join("bots").join(bot_id).join("skills").join(&rel.id);
    if skill_dir.exists() {
        let _ = std::fs::remove_dir_all(&skill_dir);
    }
    std::fs::create_dir_all(&skill_dir).expect("skill dir");
    for (rel_path, bytes) in &rel.files {
        let dest = skill_dir.join(rel_path);
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent).expect("parent");
        }
        std::fs::write(dest, bytes).expect("write release file");
    }
    let commit = "0".repeat(40);
    let tree = rel.release.tree.sha256.clone();
    let allowed_tools_json =
        serde_json::to_string(&rel.release.tool_policy).expect("allowed tools json");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT OR REPLACE INTO bot_skills (bot_id, skill_id, git_commit, tree_sha256, pinned_by, pinned_at) \
             VALUES (?1, ?2, ?3, ?4, 'owner', 1)",
            params![bot_id, rel.id, commit, tree],
        )?;
        conn.execute(
            "INSERT OR REPLACE INTO bot_skill_catalog \
             (bot_id, skill_id, git_commit, tree_sha256, name, description, manifest_json, instructions_bytes, version, origin, allowed_tools_json, pinned_by, pinned_at) \
             VALUES (?1, ?2, ?3, ?4, ?2, 'seeded', '{}', ?5, ?6, 'owner', ?7, 'owner', 1)",
            params![
                bot_id,
                rel.id,
                commit,
                tree,
                rel.raw_skill_md.len() as i64,
                rel.release.version,
                allowed_tools_json
            ],
        )?;
        Ok(())
    })
    .expect("seed reviewed pin");
}

#[cfg(unix)]
fn setup_bot_skill_fixture(
    prefix: &str,
    slug: &str,
) -> (
    std::path::PathBuf,
    std::sync::Arc<af_desk_db::DeskDb>,
    String,
) {
    use std::os::unix::fs::PermissionsExt;

    let root = std::env::temp_dir().join(format!(
        "{prefix}-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(&root).expect("create root");
    let migrations = af_desk_db::test_support::migrations_dir();
    let db = std::sync::Arc::new(
        af_desk_db::DeskDb::open(&root.join("agentflow.db"), Some(&migrations)).expect("open db"),
    );
    let bot = db
        .create_bot_with_actor(
            &json!({"slug": slug, "displayName": slug, "kind": "specialist", "role": "ops"}),
            "desktop_owner:local-human",
        )
        .expect("create bot");
    let bot_id = bot["botId"].as_str().expect("botId").to_string();
    let fake_af = root.join("fake-af");
    std::fs::write(&fake_af, "#!/bin/sh\necho '--pin-manifest'\nexit 0\n").expect("fake af");
    std::fs::set_permissions(&fake_af, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    std::fs::write(
        root.join("tools.lock.json"),
        json!({"schema": 1, "af": {"path": fake_af}}).to_string(),
    )
    .expect("tools.lock.json");
    (root, db, bot_id)
}

#[cfg(unix)]
#[tokio::test]
async fn revoked_reviewed_bot_pin_is_blocked_on_new_turn_and_resume_does_not_escalate() {
    let (root, db, bot_id) = setup_bot_skill_fixture("af-bot-revoked-pin", "revoked-bot");
    let active = af_skill_bundle::registry::find_reviewed_release("project-review", "1.0.1")
        .expect("registry")
        .expect("project-review@1.0.1");
    assert!(!active.release.revoked);
    let revoked = af_skill_bundle::registry::find_reviewed_release("project-review", "1.0.0")
        .expect("registry")
        .expect("project-review@1.0.0");
    assert!(revoked.release.revoked);

    seed_reviewed_release_pin(&db, &root, &bot_id, active);

    let active_ctx = BotSkillContext::prepare(
        std::sync::Arc::clone(&db),
        root.clone(),
        &bot_id,
        Some(SkillTransport::Stdio),
        ResolvedPermission::for_bot(crate::cli_turn_types::ToolProfile::ReadOnlyExplorer),
        BotTurnContext::Direct,
        ("/skill project-review", "/skill project-review"),
    )
    .await;
    assert!(
        active_ctx.attachment().is_some(),
        "active reviewed pin must attach for ReadOnlyExplorer"
    );
    let active_snapshot = active_ctx.native.expect("in-flight active session");
    let active_digest = sha256_lower_hex(active.raw_skill_md);
    assert_eq!(active_snapshot.pins.len(), 1);
    assert_eq!(active_snapshot.pins[0].source, "reviewed");
    assert_eq!(active_snapshot.pins[0].version.as_deref(), Some("1.0.1"));
    assert_eq!(active_snapshot.pins[0].digest, active_digest);
    assert!(active_snapshot.manifest_path.is_file());

    let narrowed_resume_ctx = BotSkillContext::prepare(
        std::sync::Arc::clone(&db),
        root.clone(),
        &bot_id,
        Some(SkillTransport::Stdio),
        ResolvedPermission::from_parts(
            crate::cli_turn_types::ToolProfile::WriteWorker,
            crate::cli_turn_types::TurnPermissionPolicy::UnattendedReject,
            false,
        ),
        BotTurnContext::Direct,
        ("/skill project-review", "/skill project-review"),
    )
    .await;
    assert!(
        narrowed_resume_ctx.attachment().is_none(),
        "UnattendedReject resume must not attach even when active pin exists"
    );
    assert!(narrowed_resume_ctx.events.is_empty());
    assert_eq!(narrowed_resume_ctx.prompt, "/skill project-review");

    seed_reviewed_release_pin(&db, &root, &bot_id, revoked);

    let new_turn_ctx = BotSkillContext::prepare(
        db,
        root.clone(),
        &bot_id,
        Some(SkillTransport::Stdio),
        ResolvedPermission::for_bot(crate::cli_turn_types::ToolProfile::ReadOnlyExplorer),
        BotTurnContext::Direct,
        ("/skill project-review", "/skill project-review"),
    )
    .await;
    assert!(
        new_turn_ctx.attachment().is_none(),
        "revoked pin must not attach on a new turn"
    );
    assert!(new_turn_ctx.events.is_empty());
    assert_eq!(
        new_turn_ctx.prompt,
        "Nara could not verify the requested skill (project-review (skill_revoked)). Do not substitute local files or claim the skill was applied. Report this limitation.\n\n/skill project-review"
    );

    assert_eq!(active_snapshot.pins[0].source, "reviewed");
    assert_eq!(active_snapshot.pins[0].version.as_deref(), Some("1.0.1"));
    assert_eq!(active_snapshot.pins[0].digest, active_digest);
    assert!(active_snapshot.manifest_path.is_file());
    let _ = std::fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[tokio::test]
async fn mixed_active_and_revoked_bot_pins_keep_only_active_pin() {
    let (root, db, bot_id) = setup_bot_skill_fixture("af-bot-mixed-pins", "mixed-bot");
    let active = af_skill_bundle::registry::find_reviewed_release("project-review", "1.0.1")
        .expect("registry")
        .expect("project-review@1.0.1");
    assert!(!active.release.revoked);
    let revoked = af_skill_bundle::registry::reviewed_releases()
        .expect("registry")
        .iter()
        .find(|rel| rel.release.revoked && !rel.release.purged && rel.id != active.id)
        .expect("distinct revoked reviewed release");

    seed_reviewed_release_pin(&db, &root, &bot_id, active);
    seed_reviewed_release_pin(&db, &root, &bot_id, revoked);

    let session = super::super::prepare_bot_catalog(
        db.clone(),
        root.clone(),
        &bot_id,
        SkillTransport::Stdio,
        "",
        None,
    )
    .await
    .expect("active pin must survive alongside revoked pin");
    assert_eq!(session.pins.len(), 1);
    assert_eq!(session.pins[0].name, active.id);
    assert_eq!(session.pins[0].source, "reviewed");
    assert_eq!(session.pins[0].version.as_deref(), Some("1.0.1"));
    assert_eq!(
        session.pins[0].digest,
        sha256_lower_hex(active.raw_skill_md)
    );

    for withdrawn_id in ["grilling", "plan-reviewer"] {
        let withdrawn = af_skill_bundle::registry::find_reviewed_release(withdrawn_id, "1.0.0")
            .expect("registry")
            .expect("withdrawn release");
        seed_reviewed_release_pin(&db, &root, &bot_id, withdrawn);

        let listed = db.list_bot_skills(&bot_id).expect("list bot skills");
        let entry = listed
            .iter()
            .find(|item| item["skillId"] == withdrawn_id)
            .expect("withdrawn pin stays listed");
        assert!(
            entry["withdrawn"]["reason"]
                .as_str()
                .is_some_and(|s| !s.is_empty()),
            "list_bot_skills must expose withdrawn.reason for {withdrawn_id}: {entry}"
        );
        assert!(
            entry["withdrawn"]["replacement"]
                .as_str()
                .is_some_and(|s| !s.is_empty()),
            "list_bot_skills must expose withdrawn.replacement for {withdrawn_id}: {entry}"
        );

        let session_after = super::super::prepare_bot_catalog(
            db.clone(),
            root.clone(),
            &bot_id,
            SkillTransport::Stdio,
            "",
            None,
        )
        .await
        .expect("active pin must survive alongside withdrawn pin");
        assert_eq!(session_after.pins.len(), 1);
        assert_eq!(session_after.pins[0].name, active.id);

        let query = format!("/skill {withdrawn_id}");
        let ctx = BotSkillContext::prepare(
            db.clone(),
            root.clone(),
            &bot_id,
            Some(SkillTransport::Stdio),
            ResolvedPermission::for_bot(crate::cli_turn_types::ToolProfile::ReadOnlyExplorer),
            BotTurnContext::Direct,
            (&query, &query),
        )
        .await;
        assert!(
            ctx.prompt
                .contains(&format!("{withdrawn_id} (skill_revoked:"))
                && ctx.prompt.contains("replacement:"),
            "bot prompt must explain withdrawn reason and replacement for {withdrawn_id}: {}",
            ctx.prompt
        );
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[tokio::test]
async fn imported_revoked_reviewed_skill_is_blocked_and_active_sibling_allowed() {
    use af_desk_db::{ImportBotSkillFile, ImportBotSkillInput};

    let (root, db, bot_id) = setup_bot_skill_fixture("af-bot-import-revoked", "import-bot");
    let bots_root = root.join("bots");
    let revoked = af_skill_bundle::registry::find_reviewed_release("project-review", "1.0.0")
        .expect("registry")
        .expect("project-review@1.0.0");
    assert!(revoked.release.revoked);

    db.install_imported_bot_skill(
        &bot_id,
        &bots_root,
        ImportBotSkillInput {
            skill_id: "imported-revoked-copy".into(),
            name: "imported-revoked-copy".into(),
            description: "renamed revoked copy".into(),
            triggers: vec![],
            allowed_tools: vec![],
            version: None,
            instructions_bytes: revoked.raw_skill_md.len() as i64,
            files: revoked
                .files
                .iter()
                .map(|(rel_path, bytes)| ImportBotSkillFile {
                    rel_path: (*rel_path).to_string(),
                    bytes: bytes.to_vec(),
                })
                .collect(),
        },
    )
    .expect("import revoked copy");
    assert!(
        super::super::prepare_bot_catalog(
            std::sync::Arc::clone(&db),
            root.clone(),
            &bot_id,
            SkillTransport::Stdio,
            "",
            None,
        )
        .await
        .is_none(),
        "imported revoked SKILL.md under renamed slug must be blocked"
    );

    let revoked_text = std::str::from_utf8(revoked.raw_skill_md).expect("utf8");
    let tweaked_frontmatter = revoked_text.replacen("description:", "description: copy ", 1);
    db.install_imported_bot_skill(
        &bot_id,
        &bots_root,
        ImportBotSkillInput {
            skill_id: "imported-revoked-body".into(),
            name: "imported-revoked-body".into(),
            description: "tweaked frontmatter revoked copy".into(),
            triggers: vec![],
            allowed_tools: vec![],
            version: None,
            instructions_bytes: tweaked_frontmatter.len() as i64,
            files: vec![ImportBotSkillFile {
                rel_path: "SKILL.md".into(),
                bytes: tweaked_frontmatter.into_bytes(),
            }],
        },
    )
    .expect("import tweaked revoked body");
    assert!(
        super::super::prepare_bot_catalog(
            std::sync::Arc::clone(&db),
            root.clone(),
            &bot_id,
            SkillTransport::Stdio,
            "",
            None,
        )
        .await
        .is_none(),
        "imported revoked body with altered frontmatter must be blocked"
    );

    let active_ui =
        af_skill_bundle::registry::find_reviewed_release("multi-platform-ui-design", "1.0.1")
            .expect("registry")
            .expect("multi-platform-ui-design@1.0.1");
    assert!(!active_ui.release.revoked);
    seed_reviewed_release_pin(&db, &root, &bot_id, active_ui);

    let session = super::super::prepare_bot_catalog(
        db.clone(),
        root.clone(),
        &bot_id,
        SkillTransport::Stdio,
        "",
        None,
    )
    .await
    .expect("active multi-platform-ui-design@1.0.1 must remain allowed");
    assert_eq!(session.pins.len(), 1);
    assert_eq!(session.pins[0].name, "multi-platform-ui-design");
    assert_eq!(session.pins[0].version.as_deref(), Some("1.0.1"));
    let _ = std::fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[test]
fn revocation_check_uses_resolved_snapshot_bytes_without_disk_reread() {
    let (root, db, bot_id) = setup_bot_skill_fixture("af-bot-revoked-snapshot", "snap-bot");
    let bots_root = root.join("bots");
    let active_ui =
        af_skill_bundle::registry::find_reviewed_release("multi-platform-ui-design", "1.0.1")
            .expect("registry")
            .expect("multi-platform-ui-design@1.0.1");
    let revoked_ui =
        af_skill_bundle::registry::find_reviewed_release("multi-platform-ui-design", "1.0.0")
            .expect("registry")
            .expect("multi-platform-ui-design@1.0.0");
    let revoked_review =
        af_skill_bundle::registry::find_reviewed_release("project-review", "1.0.0")
            .expect("registry")
            .expect("project-review@1.0.0");
    assert!(!active_ui.release.revoked);
    assert!(revoked_ui.release.revoked);
    assert!(revoked_review.release.revoked);

    seed_reviewed_release_pin(&db, &root, &bot_id, active_ui);
    let resolved_active = db
        .resolve_pinned_bot_skill_for_turn(&bot_id, &bots_root, &active_ui.id)
        .expect("resolve active ui skill");
    std::fs::remove_file(
        bots_root
            .join(&bot_id)
            .join("skills")
            .join(&active_ui.id)
            .join("SKILL.md"),
    )
    .expect("remove active SKILL.md");
    assert!(
        !super::super::is_revoked_reviewed_pin(
            &resolved_active.skill_id,
            resolved_active.version.as_deref(),
            &resolved_active.tree_sha256,
            &resolved_active.raw_skill_md,
            &resolved_active.instructions_md,
        ),
        "active snapshot must remain allowed even after SKILL.md is removed on disk"
    );

    seed_reviewed_release_pin(&db, &root, &bot_id, revoked_ui);
    let resolved_revoked = db
        .resolve_pinned_bot_skill_for_turn(&bot_id, &bots_root, &revoked_ui.id)
        .expect("resolve revoked ui skill");
    std::fs::write(
        bots_root
            .join(&bot_id)
            .join("skills")
            .join(&revoked_ui.id)
            .join("SKILL.md"),
        active_ui.raw_skill_md,
    )
    .expect("swap revoked SKILL.md to active bytes");
    assert!(
        super::super::is_revoked_reviewed_pin(
            "renamed-revoked-ui",
            None,
            "0000000000000000000000000000000000000000000000000000000000000000",
            &resolved_revoked.raw_skill_md,
            &resolved_revoked.instructions_md,
        ),
        "revoked snapshot must stay blocked even after on-disk SKILL.md is swapped to active bytes"
    );

    let fallback_raw = format!(
        "---\nname: fallback-copy\nallowed-tools: Bash\n---\n\n{}\n",
        revoked_review.parsed.instructions_md
    );
    assert!(
        af_skill_bundle::skill_md::parse_desk_skill_md(fallback_raw.as_bytes()).is_err(),
        "fixture must exercise fallback frontmatter path"
    );
    assert!(
        super::super::is_revoked_reviewed_pin(
            "fallback-copy",
            None,
            "0000000000000000000000000000000000000000000000000000000000000000",
            fallback_raw.as_bytes(),
            &revoked_review.parsed.instructions_md,
        ),
        "revoked body with invalid frontmatter must still be blocked"
    );
    let _ = std::fs::remove_dir_all(&root);
}
