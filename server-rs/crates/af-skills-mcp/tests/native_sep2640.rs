#![cfg(feature = "sep2640-beta")]

mod common;

use af_skills_mcp::beta_sep2640::{BETA_PROTOCOL_VERSION, CACHE_TTL_MS, SKILLS_EXTENSION_KEY};
use af_skills_mcp::publish::load_embedded_publish_config;
use af_skills_mcp::wire::{ProtocolMode, SkillsWireState};
use common::{
    PROTOCOL_META_KEY, QA_LEGACY_URI, QA_NATIVE_URI, qa_summary_source, validate_cacheable,
    validate_native_skill, verify_read_bytes,
};
use serde_json::{Value, json};

type Mutation = Box<dyn Fn(&mut Value)>;

fn call(wire: &SkillsWireState, method: &str, params: Value) -> Value {
    wire.dispatch_request(&json!({"jsonrpc":"2.0","id":1,"method":method,"params":params}))
        .expect("response")
}

fn native_params(mut params: Value) -> Value {
    params["_meta"] = json!({ PROTOCOL_META_KEY: BETA_PROTOCOL_VERSION });
    params
}

fn wires() -> Vec<SkillsWireState> {
    [ProtocolMode::Unified, ProtocolMode::Sep2640Only]
        .into_iter()
        .map(|mode| SkillsWireState::from_embedded_with_mode(None, mode).expect("wire"))
        .collect()
}

#[test]
fn discover_declares_resources_and_skills_extension_without_directory_read() {
    for wire in wires() {
        let disc = call(&wire, "server/discover", native_params(json!({})));
        let result = &disc["result"];
        validate_cacheable(result, CACHE_TTL_MS, "public").expect("cacheable");
        assert_eq!(result["supportedVersions"], json!([BETA_PROTOCOL_VERSION]));
        assert_eq!(result["capabilities"]["resources"], json!({}));
        assert_eq!(
            result["capabilities"]["extensions"],
            json!({ SKILLS_EXTENSION_KEY: {} })
        );
        assert_eq!(
            result["_meta"]["io.modelcontextprotocol/serverInfo"]["name"],
            "desk-skills"
        );
        assert!(result.get("protocolVersion").is_none());
        assert!(result.get("serverInfo").is_none());
    }
    let unified = SkillsWireState::from_embedded_with_mode(None, ProtocolMode::Unified).unwrap();
    let caps = call(&unified, "server/discover", json!({}))["result"]["capabilities"].clone();
    assert!(caps["tools"].is_object() && caps["prompts"].is_object());
    let only = SkillsWireState::from_embedded_with_mode(None, ProtocolMode::Sep2640Only).unwrap();
    let caps = call(&only, "server/discover", json!({}))["result"]["capabilities"].clone();
    assert!(caps.get("tools").is_none() && caps.get("prompts").is_none());
}

#[test]
fn list_get_read_are_spec_shaped_and_bytes_match_advertised_digest() {
    let source = qa_summary_source();
    let expected_total = load_embedded_publish_config()
        .expect("publish config")
        .len();
    for wire in wires() {
        let mut all_skills = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let params = match &cursor {
                Some(c) => json!({ "cursor": c }),
                None => json!({}),
            };
            let list = call(&wire, "skills/list", params);
            validate_cacheable(&list["result"], CACHE_TTL_MS, "public").expect("list cacheable");
            let page = list["result"]["skills"].as_array().expect("skills");
            all_skills.extend(page.iter().cloned());
            cursor = list["result"]
                .get("nextCursor")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            if cursor.is_none() {
                break;
            }
        }
        assert_eq!(all_skills.len(), expected_total);
        assert_eq!(all_skills[0]["uri"], QA_NATIVE_URI);
        validate_native_skill(&all_skills[0], &source).expect("listed skill valid");

        let got = call(&wire, "skills/get", json!({"uri": QA_NATIVE_URI}));
        validate_cacheable(&got["result"], CACHE_TTL_MS, "public").expect("get cacheable");
        assert_eq!(got["result"]["skill"], all_skills[0]);
        assert!(got["result"].get("files").is_none());
        assert!(got["result"]["skill"].get("manifest").is_none());

        let read = call(&wire, "resources/read", json!({"uri": QA_NATIVE_URI}));
        validate_cacheable(&read["result"], CACHE_TTL_MS, "public").expect("read cacheable");
        let contents = read["result"]["contents"].as_array().expect("contents");
        assert_eq!(contents.len(), 1);
        assert_eq!(contents[0]["uri"], QA_NATIVE_URI);
        assert_eq!(contents[0]["mimeType"], "text/markdown");
        let text = contents[0]["text"].as_str().expect("text");
        assert_eq!(text, source);
        verify_read_bytes(&all_skills[0]["resources"][0], text).expect("advertised bytes");

        for retired in [
            "tdd",
            "solid-architecture-review",
            "code-generation-discipline",
            "comment-authoring-discipline",
            "grilling",
            "plan-reviewer",
        ] {
            assert!(
                !all_skills
                    .iter()
                    .any(|s| s["frontmatter"]["name"] == retired),
                "retired skill '{retired}' must not be published"
            );
        }

        let design = all_skills
            .iter()
            .find(|s| s["frontmatter"]["name"] == "codebase-design")
            .expect("codebase-design skill published");
        let design_resources = design["resources"].as_array().expect("design resources");
        assert!(design_resources.len() >= 3);
        let deepening_res = design_resources
            .iter()
            .find(|r| {
                r["uri"] == "skill://desk/releases/1.0.0/codebase-design/references/DEEPENING.md"
            })
            .expect("codebase-design deepening companion");
        let deepening_read = call(
            &wire,
            "resources/read",
            json!({"uri": deepening_res["uri"]}),
        );
        validate_cacheable(&deepening_read["result"], CACHE_TTL_MS, "public")
            .expect("companion read cacheable");
        let deepening_text = deepening_read["result"]["contents"][0]["text"]
            .as_str()
            .expect("deepening text");
        verify_read_bytes(deepening_res, deepening_text).expect("companion bytes match digest");

        let unknown_companion = call(
            &wire,
            "resources/read",
            json!({"uri": "skill://desk/releases/1.0.0/codebase-design/references/nonexistent.md"}),
        );
        assert_eq!(unknown_companion["error"]["code"], -32602);

        let mut all_resources = Vec::new();
        let mut res_cursor: Option<String> = None;
        loop {
            let params = match &res_cursor {
                Some(c) => native_params(json!({ "cursor": c })),
                None => native_params(json!({})),
            };
            let res_list = call(&wire, "resources/list", params);
            validate_cacheable(&res_list["result"], CACHE_TTL_MS, "public")
                .expect("resources/list cacheable");
            let page = res_list["result"]["resources"]
                .as_array()
                .expect("resources array");
            all_resources.extend(page.iter().cloned());
            res_cursor = res_list["result"]
                .get("nextCursor")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            if res_cursor.is_none() {
                break;
            }
        }
        assert!(all_resources.len() > expected_total);
        let listed_deepening = all_resources
            .iter()
            .find(|r| {
                r["uri"] == "skill://desk/releases/1.0.0/codebase-design/references/DEEPENING.md"
            })
            .expect("companion listed in native resources/list");
        assert_eq!(
            listed_deepening["name"],
            "codebase-design/references/DEEPENING.md"
        );
        assert_eq!(listed_deepening["mimeType"], "text/markdown");
        assert_eq!(listed_deepening["digest"], deepening_res["digest"]);
        let listed_schema = all_resources
            .iter()
            .find(|r| {
                r["uri"]
                    == "skill://desk/releases/1.1.0/security-audit/references/report-schema.json"
            })
            .expect("json companion listed in resources/list");
        assert_eq!(listed_schema["mimeType"], "application/json");
    }
}

#[test]
fn unknown_or_non_native_uris_are_invalid_params() {
    let bad_uris = [
        "skill://desk/releases/9.9.9/qa-summary/SKILL.md",
        "skill://desk/releases/1.0.0/qa-other/SKILL.md",
        "skill://desk/releases/1.0.0/qa-summary/helper.sh",
        "skill://desk/releases/1.0.0/qa-summary/../qa-summary/SKILL.md",
        "skill://desk/releases/1.0.0/qa%2dsummary/SKILL.md",
        "skill://desk/releases/1.0.0/qa-summary/SKILL.md/",
        "skill://desk/releases/1.0.0/qa-summary",
        "file:///etc/passwd",
        "",
    ];
    for wire in wires() {
        for uri in bad_uris {
            for method in ["skills/get", "resources/read"] {
                let resp = call(&wire, method, json!({"uri": uri}));
                assert_eq!(resp["error"]["code"], -32602, "{method} {uri}");
            }
        }
        for method in ["skills/get", "resources/read"] {
            let missing = call(&wire, method, json!({}));
            assert_eq!(missing["error"]["code"], -32602);
            let wrong_type = call(&wire, method, json!({"uri": 5}));
            assert_eq!(wrong_type["error"]["code"], -32602);
        }
        let legacy_get = call(&wire, "skills/get", json!({"uri": QA_LEGACY_URI}));
        assert_eq!(legacy_get["error"]["code"], -32602);
    }
}

#[test]
fn standard_only_mode_does_not_serve_native_uris() {
    let wire =
        SkillsWireState::from_embedded_with_mode(None, ProtocolMode::StandardOnly).expect("wire");
    let read = call(&wire, "resources/read", json!({"uri": QA_NATIVE_URI}));
    assert_eq!(read["error"]["code"], -32602);
    let meta_read = call(
        &wire,
        "resources/read",
        native_params(json!({"uri": QA_LEGACY_URI})),
    );
    assert!(meta_read["result"].get("ttlMs").is_none());
    assert!(meta_read["result"].get("resultType").is_none());
}

#[test]
fn generic_uris_stay_legacy_unless_request_declares_native_protocol() {
    let wire = SkillsWireState::from_embedded(None).expect("wire");
    let legacy_read = call(&wire, "resources/read", json!({"uri": QA_LEGACY_URI}));
    assert_eq!(
        legacy_read["result"]
            .as_object()
            .expect("object")
            .keys()
            .collect::<Vec<_>>(),
        vec!["contents"]
    );
    let legacy_list = call(&wire, "resources/list", json!({}));
    assert!(legacy_list["result"].get("ttlMs").is_none());

    let native_read = call(
        &wire,
        "resources/read",
        native_params(json!({"uri": QA_LEGACY_URI})),
    );
    validate_cacheable(&native_read["result"], CACHE_TTL_MS, "public").expect("read cacheable");
    assert_eq!(
        native_read["result"]["contents"],
        legacy_read["result"]["contents"]
    );
    let native_list = call(&wire, "resources/list", native_params(json!({})));
    validate_cacheable(&native_list["result"], CACHE_TTL_MS, "public").expect("list cacheable");
    assert_eq!(native_list["result"]["resources"][0]["uri"], QA_NATIVE_URI);
    assert_eq!(legacy_list["result"]["resources"][0]["uri"], QA_LEGACY_URI);
    let ping = call(&wire, "ping", native_params(json!({})));
    assert_eq!(ping["result"], json!({"resultType": "complete"}));
}

#[test]
fn validator_rejects_every_mutated_copy_of_a_valid_skill() {
    let source = qa_summary_source();
    let wire = SkillsWireState::from_embedded(None).expect("wire");
    let valid = call(&wire, "skills/get", json!({"uri": QA_NATIVE_URI}))["result"]["skill"].clone();
    validate_native_skill(&valid, &source).expect("baseline");

    let flipped_digest = {
        let digest = valid["resources"][0]["digest"].as_str().expect("digest");
        let (head, last) = digest.split_at(digest.len() - 1);
        let swap = if last == "0" { "1" } else { "0" };
        format!("{head}{swap}")
    };
    let mutations: Vec<(&str, Mutation)> = vec![
        (
            "resources removed",
            Box::new(|v| {
                v.as_object_mut().unwrap().remove("resources");
            }),
        ),
        (
            "resources emptied",
            Box::new(|v| v["resources"] = json!([])),
        ),
        (
            "SKILL.md entry replaced",
            Box::new(|v| {
                v["resources"][0]["uri"] = json!("skill://desk/releases/1.0.0/qa-summary/other.md");
            }),
        ),
        (
            "digest uppercased",
            Box::new(|v| {
                let upper = v["resources"][0]["digest"].as_str().unwrap().to_uppercase();
                v["resources"][0]["digest"] = json!(upper.replacen("SHA256:", "sha256:", 1));
            }),
        ),
        (
            "digest bit flipped",
            Box::new(move |v| {
                v["resources"][0]["digest"] = json!(flipped_digest.clone());
            }),
        ),
        (
            "digest not sha256",
            Box::new(|v| {
                v["resources"][0]["digest"] = json!("md5:00");
            }),
        ),
        (
            "size off by one",
            Box::new(|v| {
                let size = v["resources"][0]["size"].as_u64().unwrap();
                v["resources"][0]["size"] = json!(size + 1);
            }),
        ),
        (
            "name changed",
            Box::new(|v| v["frontmatter"]["name"] = json!("qa-summar")),
        ),
        (
            "description changed",
            Box::new(|v| {
                v["frontmatter"]["description"] = json!("other");
            }),
        ),
        (
            "license dropped",
            Box::new(|v| {
                v["frontmatter"].as_object_mut().unwrap().remove("license");
            }),
        ),
        (
            "frontmatter key added",
            Box::new(|v| v["frontmatter"]["extra"] = json!("x")),
        ),
        (
            "uri final segment != name",
            Box::new(|v| {
                v["uri"] = json!("skill://desk/releases/1.0.0/qa-summary-x/SKILL.md");
            }),
        ),
        (
            "uri without file",
            Box::new(|v| v["uri"] = json!("skill://qa-summary")),
        ),
    ];
    for (label, mutate) in mutations {
        let mut copy = valid.clone();
        mutate(&mut copy);
        assert!(
            validate_native_skill(&copy, &source).is_err(),
            "validator accepted mutation: {label}"
        );
    }

    let mut tampered_source = source.clone();
    tampered_source.push('x');
    assert!(validate_native_skill(&valid, &tampered_source).is_err());
    assert!(verify_read_bytes(&valid["resources"][0], &tampered_source).is_err());
    assert!(verify_read_bytes(&valid["resources"][0], &source).is_ok());
    assert!(
        validate_cacheable(
            &json!({"resultType":"inline","ttlMs":1,"cacheScope":"public"}),
            1,
            "public"
        )
        .is_err()
    );
    assert!(
        validate_cacheable(
            &json!({"resultType":"complete","ttlMs":1,"cacheScope":"session"}),
            1,
            "public"
        )
        .is_err()
    );
    assert!(
        validate_cacheable(
            &json!({"resultType":"complete","cacheScope":"public"}),
            1,
            "public"
        )
        .is_err()
    );
    assert!(
        validate_cacheable(
            &json!({"resultType":"complete","ttlMs":1,"cacheScope":"public"}),
            1,
            "private"
        )
        .is_err()
    );
}
