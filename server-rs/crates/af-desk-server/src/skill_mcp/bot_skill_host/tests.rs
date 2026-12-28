use super::*;

fn pin() -> Pin {
    Pin {
        name: "write-for-work".into(),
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
                .map(|s| s.body)
                .as_deref(),
            expected
        );
        let calls = String::from_utf8(client.input).unwrap();
        assert!(calls.contains("notifications/initialized"));
        assert!(calls.contains("tools/call"));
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
fn writing_requests_load_only_matching_skills() {
    for (query, expected) in [
        ("안녕", [false, false]),
        ("업무 메일을 다듬어 줘", [true, false]),
        ("테이블 칼럼을 바꿔 줘", [false, false]),
        ("메일 서버 설정 검토", [false, false]),
        ("에세이 원고 퇴고", [false, true]),
        ("보고서와 소설을 다듬어 줘", [true, true]),
        ("write-for-work 버전이 뭐야?", [false, false]),
        ("edit-manuscript 적용해 줘", [false, true]),
    ] {
        assert_eq!(
            ["write-for-work", "edit-manuscript"].map(|name| requested(query, name)),
            expected,
            "{query}"
        );
    }
    assert!(opted_out("스킬 없이 메일 초안 써 줘", &[]));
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
    let prompt = "메일 초안";
    for (transport, native) in [(SkillTransport::Stdio, true), (SkillTransport::Host, false)] {
        let active = materialize_manifest_session(
            &root,
            std::path::Path::new("/usr/bin/false"),
            transport,
            &[MaterializedSkillInput {
                reviewed: true,
                name: "write-for-work".into(),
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
    assert!(
        ok_ctx
            .prompt
            .contains("<loaded-skill-reference name=\"codebase-gardener\" rel=\"references/general.md\">")
    );
    assert!(ok_ctx.prompt.contains(ref_body));
    assert_eq!(ok_ctx.events.len(), 1);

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
        name: "write-for-work".into(),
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
    let loaded = ok_client.read_skill(&pin, &refs, true).await.expect("loaded");
    assert_eq!(loaded.body, "test");
    assert_eq!(loaded.references, vec![(ref_rel.to_string(), ref_body.to_string())]);

    let mut bad_client = replay(vec![
        json!({"result":{"resultType":"complete","supportedVersions":[BETA_PROTOCOL_VERSION],"capabilities":{"resources":{},"extensions":{SKILLS_EXTENSION_KEY:{}}}}}),
        json!({"result":{"resultType":"complete","skills":[entry]}}),
        json!({"result":{"resultType":"complete","skill":entry}}),
        json!({"result":{"resultType":"complete","contents":[{"uri":skill_uri,"text":"test"}]}}),
        json!({"result":{"resultType":"complete","contents":[{"uri":ref_uri,"text":"FAKE"}]}}),
    ]);
    assert!(bad_client.discover().await.unwrap());
    assert!(bad_client.read_skill(&pin, &refs, true).await.is_none());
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
        name: "too-big-body".into(),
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
    assert!(
        ok_ctx
            .prompt
            .contains("<loaded-skill-reference name=\"security-audit\" rel=\"references/fitting.md\">")
    );
    assert!(ok_ctx.prompt.contains(fit_body));
    assert!(!ok_ctx.prompt.contains(big_rel));
    assert_eq!(ok_ctx.events.len(), 1);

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
async fn default_host_skill_transport_delivers_verified_body_and_event_and_rejects_tamper() {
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
            description: "sample".into(),
            mandatory: false,
            skill_md_bytes: verified_body.as_bytes().to_vec(),
            companion_files: vec![],
        }],
        "catalog".into(),
    )
    .expect("materialize ok session");
    let mut ok_ctx = BotSkillContext {
        prompt: "메일 초안을 써 줘".into(),
        ..Default::default()
    };
    ok_ctx
        .attach(ok_session, BotTurnContext::Direct, "메일 초안을 써 줘")
        .await;
    assert!(ok_ctx.attachment().is_none());
    assert!(
        ok_ctx
            .prompt
            .contains("<loaded-skill name=\"write-for-work\">")
    );
    assert!(ok_ctx.prompt.contains(verified_body));
    assert_eq!(ok_ctx.events.len(), 1);
    assert_eq!(ok_ctx.events[0]["kind"], "skill");
    assert_eq!(ok_ctx.events[0]["name"], "write-for-work");
    assert_eq!(ok_ctx.events[0]["status"], "done");
    assert_eq!(ok_ctx.events[0]["summary"], "MCP 본문 확인");

    let bad_bin = write_fake_mcp("fake-mcp-tamper.sh", "TAMPERED_HOST_BODY");
    let bad_session = materialize_manifest_session(
        &root,
        &bad_bin,
        SkillTransport::Host,
        &[MaterializedSkillInput {
            reviewed: true,
            name: "write-for-work".into(),
            description: "sample".into(),
            mandatory: false,
            skill_md_bytes: verified_body.as_bytes().to_vec(),
            companion_files: vec![],
        }],
        "catalog".into(),
    )
    .expect("materialize bad session");
    let mut bad_ctx = BotSkillContext {
        prompt: "메일 초안을 써 줘".into(),
        ..Default::default()
    };
    bad_ctx
        .attach(bad_session, BotTurnContext::Direct, "메일 초안을 써 줘")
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
    assert!(!code_filter.allows_ref("references/general.md"));
}
