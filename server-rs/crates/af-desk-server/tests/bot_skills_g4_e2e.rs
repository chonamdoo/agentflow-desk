#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;

use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server};
use af_redact::encode_base64;
use bytes::Bytes;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TOKEN: &str = "skills-tone-test-token-0123456789abcdef";

const DEFLATED_SKILL_ZIP: &[u8] = &[
    0x50, 0x4b, 0x03, 0x04, 0x14, 0x00, 0x00, 0x00, 0x08, 0x00, 0x4d, 0x0f, 0x88, 0x5d, 0x5b, 0x39,
    0x75, 0x2a, 0x4d, 0x00, 0x00, 0x00, 0x5c, 0x00, 0x00, 0x00, 0x17, 0x00, 0x00, 0x00, 0x64, 0x65,
    0x66, 0x6c, 0x61, 0x74, 0x65, 0x64, 0x2d, 0x73, 0x6b, 0x69, 0x6c, 0x6c, 0x2f, 0x53, 0x4b, 0x49,
    0x4c, 0x4c, 0x2e, 0x6d, 0x64, 0xd3, 0xd5, 0xd5, 0xe5, 0xca, 0x4b, 0xcc, 0x4d, 0xb5, 0x52, 0x48,
    0x49, 0x4d, 0xcb, 0x49, 0x2c, 0x49, 0x4d, 0xd1, 0x2d, 0xce, 0xce, 0xcc, 0xc9, 0xe1, 0x4a, 0x49,
    0x2d, 0x4e, 0x2e, 0xca, 0x2c, 0x28, 0xc9, 0xcc, 0xcf, 0xb3, 0x52, 0x70, 0x81, 0xc8, 0x29, 0x54,
    0x65, 0x16, 0x28, 0x94, 0xa4, 0x16, 0x97, 0x70, 0xe9, 0x02, 0xb5, 0x71, 0x29, 0xc3, 0xc4, 0x53,
    0xb8, 0x42, 0x8b, 0x53, 0x61, 0x06, 0x28, 0x24, 0xe7, 0xa4, 0x26, 0xe6, 0xe5, 0x54, 0xea, 0x71,
    0x01, 0x00, 0x50, 0x4b, 0x03, 0x04, 0x14, 0x00, 0x00, 0x00, 0x08, 0x00, 0x4d, 0x0f, 0x88, 0x5d,
    0xc7, 0x24, 0x66, 0xa2, 0x13, 0x00, 0x00, 0x00, 0x11, 0x00, 0x00, 0x00, 0x22, 0x00, 0x00, 0x00,
    0x64, 0x65, 0x66, 0x6c, 0x61, 0x74, 0x65, 0x64, 0x2d, 0x73, 0x6b, 0x69, 0x6c, 0x6c, 0x2f, 0x72,
    0x65, 0x66, 0x65, 0x72, 0x65, 0x6e, 0x63, 0x65, 0x73, 0x2f, 0x67, 0x75, 0x69, 0x64, 0x65, 0x2e,
    0x6d, 0x64, 0x0b, 0x4a, 0x4d, 0x4b, 0x2d, 0x4a, 0xcd, 0x4b, 0x4e, 0x55, 0x48, 0xce, 0xcf, 0x2b,
    0x49, 0xcd, 0x2b, 0x01, 0x00, 0x50, 0x4b, 0x01, 0x02, 0x14, 0x03, 0x14, 0x00, 0x00, 0x00, 0x08,
    0x00, 0x4d, 0x0f, 0x88, 0x5d, 0x5b, 0x39, 0x75, 0x2a, 0x4d, 0x00, 0x00, 0x00, 0x5c, 0x00, 0x00,
    0x00, 0x17, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x80, 0x01, 0x00,
    0x00, 0x00, 0x00, 0x64, 0x65, 0x66, 0x6c, 0x61, 0x74, 0x65, 0x64, 0x2d, 0x73, 0x6b, 0x69, 0x6c,
    0x6c, 0x2f, 0x53, 0x4b, 0x49, 0x4c, 0x4c, 0x2e, 0x6d, 0x64, 0x50, 0x4b, 0x01, 0x02, 0x14, 0x03,
    0x14, 0x00, 0x00, 0x00, 0x08, 0x00, 0x4d, 0x0f, 0x88, 0x5d, 0xc7, 0x24, 0x66, 0xa2, 0x13, 0x00,
    0x00, 0x00, 0x11, 0x00, 0x00, 0x00, 0x22, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x80, 0x01, 0x82, 0x00, 0x00, 0x00, 0x64, 0x65, 0x66, 0x6c, 0x61, 0x74, 0x65, 0x64,
    0x2d, 0x73, 0x6b, 0x69, 0x6c, 0x6c, 0x2f, 0x72, 0x65, 0x66, 0x65, 0x72, 0x65, 0x6e, 0x63, 0x65,
    0x73, 0x2f, 0x67, 0x75, 0x69, 0x64, 0x65, 0x2e, 0x6d, 0x64, 0x50, 0x4b, 0x05, 0x06, 0x00, 0x00,
    0x00, 0x00, 0x02, 0x00, 0x02, 0x00, 0x95, 0x00, 0x00, 0x00, 0xd5, 0x00, 0x00, 0x00, 0x00, 0x00,
];

fn zip_crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn build_stored_zip(entries: &[(&str, &[u8], u32)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for &(name, data, ext_attr) in entries {
        let crc = zip_crc32(data);
        let offset = u32::try_from(out.len()).expect("zip offset");
        let name_bytes = name.as_bytes();
        let name_len = u16::try_from(name_bytes.len()).expect("name len");
        let size = u32::try_from(data.len()).expect("data len");

        out.extend_from_slice(b"PK\x03\x04");
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&name_len.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(data);

        central.extend_from_slice(b"PK\x01\x02");
        central.extend_from_slice(&0x0314u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&name_len.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&ext_attr.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name_bytes);
    }

    let cd_offset = u32::try_from(out.len()).expect("cd offset");
    let cd_size = u32::try_from(central.len()).expect("cd size");
    let count = u16::try_from(entries.len()).expect("entry count");
    out.extend_from_slice(&central);
    out.extend_from_slice(b"PK\x05\x06");
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

struct Fixture {
    server: RunningServer,
    root: PathBuf,
}

impl Fixture {
    async fn start() -> Self {
        let root = std::env::temp_dir().join(format!("skills-tone-{}", uuid::Uuid::new_v4()));
        let lock_home = root.join("lock");
        fs::create_dir_all(&lock_home).expect("create server lock directory");
        let server = spawn_server(
            Config {
                port: 0,
                host: "127.0.0.1".to_string(),
                token: TOKEN.to_string(),
                allowed_origins: Vec::new(),
                legacy_upstream: None,
                shadow_log: None,
                lock_home,
                data_dir: Some(root.join("data")),
                web_dir: None,
                migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
                version: "skills-tone-test".to_string(),
                instance_id: "skills-tone-test".to_string(),
                attach_port: None,
                headless_host: false,
                enable_ssh_attach: false,
                host_mode: HostMode::Normal,
                resume_cmd: None,
            },
            None,
        )
        .await
        .expect("start server");
        Self { server, root }
    }

    async fn request_with_token(
        &self,
        method: Method,
        path: &str,
        body: Value,
        token: &str,
    ) -> (StatusCode, Value) {
        let addr = self.server.local_addr;
        let stream = TcpStream::connect(addr).await.expect("connect");
        let io = TokioIo::new(stream);
        let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
            .await
            .expect("handshake");
        tokio::spawn(async move {
            let _ = conn.await;
        });

        let payload = if body.is_null() {
            Bytes::new()
        } else {
            Bytes::from(serde_json::to_vec(&body).expect("json body"))
        };
        let mut builder = Request::builder()
            .method(method)
            .uri(path)
            .header("host", addr.to_string());
        if !token.is_empty() {
            builder = builder.header("authorization", format!("Bearer {token}"));
        }
        if !payload.is_empty() {
            builder = builder.header("content-type", "application/json");
        }
        let req = builder.body(Full::new(payload)).expect("request");
        let resp = sender.send_request(req).await.expect("response");
        let status = resp.status();
        let raw = resp.into_body().collect().await.expect("body").to_bytes();
        let value = serde_json::from_slice(&raw)
            .unwrap_or_else(|_| json!({ "raw": String::from_utf8_lossy(&raw).to_string() }));
        (status, value)
    }

    async fn request(&self, method: Method, path: &str, body: Value) -> (StatusCode, Value) {
        self.request_with_token(method, path, body, TOKEN).await
    }

    async fn finish(self) {
        self.server.shutdown().await;
        let _ = fs::remove_dir_all(self.root);
    }
}

#[tokio::test]
async fn bot_skills_zip_import_and_unpin_g4_e2e() {
    let f = Fixture::start().await;

    let (st, created) = f
        .request(
            Method::POST,
            "/api/bots",
            json!({
                "botId": "bot-g4-g1",
                "slug": "bot-g4-g1",
                "displayName": "스킬·말투 테스트 봇",
                "instructionsMd": "핵심 역할: API 문서를 검증합니다."
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");

    let (st, deflated_res) = f
        .request(
            Method::POST,
            "/api/bots/bot-g4-g1/skills/import",
            json!({
                "fileName": "deflated-skill.zip",
                "zipBase64": encode_base64(DEFLATED_SKILL_ZIP),
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{deflated_res}");
    assert_eq!(deflated_res["ok"], true);
    assert_eq!(deflated_res["skill"]["skillId"], "deflated-skill");
    assert_eq!(deflated_res["skill"]["origin"], "imported");
    assert!(
        f.root
            .join("data/bots/bot-g4-g1/skills/deflated-skill/SKILL.md")
            .is_file()
    );
    assert!(
        f.root
            .join("data/bots/bot-g4-g1/skills/deflated-skill/references/guide.md")
            .is_file()
    );

    let v1_skill_md =
        b"---\nname: stored-check\ndescription: Stored ZIP skill\n---\n\n# Stored Check\nVerify endpoints.";
    let stored_zip = build_stored_zip(&[
        ("SKILL.md", v1_skill_md, 0),
        ("scripts/run.sh", b"#!/bin/sh\necho inert\n", 0),
    ]);
    let (st, stored_res) = f
        .request(
            Method::POST,
            "/api/bots/bot-g4-g1/skills/import",
            json!({
                "fileName": "stored-check.zip",
                "zipBase64": encode_base64(&stored_zip),
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{stored_res}");
    assert_eq!(stored_res["skill"]["skillId"], "stored-check");
    assert_eq!(stored_res["skill"]["name"], "stored-check");
    assert_eq!(stored_res["skill"]["description"], "Stored ZIP skill");
    let v1_tree_sha = stored_res["skill"]["treeSha256"]
        .as_str()
        .expect("v1 treeSha256")
        .to_string();
    assert!(
        stored_res["skill"]["manifest"]
            .as_array()
            .expect("manifest")
            .iter()
            .any(|e| e["relPath"] == "scripts/run.sh" && e["inert"] == true)
    );

    let minimal_fm_zip = build_stored_zip(&[(
        "SKILL.md",
        b"---\r\nname: \"Minimal Display\"\r\ndescription: 'Preserves minimal frontmatter: details'\r\nversion: 1.2.3\r\n---\r\n\r\n# Ignored Heading\nFallback body line.",
        0,
    )]);
    let (st, minimal_res) = f
        .request(
            Method::POST,
            "/api/bots/bot-g4-g1/skills/import",
            json!({
                "fileName": "unrelated-archive.zip",
                "zipBase64": encode_base64(&minimal_fm_zip),
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{minimal_res}");
    assert_eq!(minimal_res["skill"]["skillId"], "minimal-display");
    assert_eq!(minimal_res["skill"]["name"], "Minimal Display");
    assert_eq!(
        minimal_res["skill"]["description"],
        "Preserves minimal frontmatter: details"
    );
    assert_eq!(minimal_res["skill"]["version"], "1.2.3");

    let (st, listed) = f
        .request(Method::GET, "/api/bots/bot-g4-g1/skills", Value::Null)
        .await;
    assert_eq!(st, StatusCode::OK, "{listed}");
    let skill_ids: Vec<&str> = listed["skills"]
        .as_array()
        .expect("skills array")
        .iter()
        .filter_map(|s| s["skillId"].as_str())
        .collect();
    assert_eq!(
        skill_ids,
        vec!["deflated-skill", "minimal-display", "stored-check"]
    );

    let traversal_zip = build_stored_zip(&[("../evil/SKILL.md", b"# Bad", 0)]);
    let (st, bad_zip_res) = f
        .request(
            Method::POST,
            "/api/bots/bot-g4-g1/skills/import",
            json!({ "zipBase64": encode_base64(&traversal_zip) }),
        )
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{bad_zip_res}");
    assert_eq!(bad_zip_res["error"]["code"], "zip_slip_blocked");

    let symlink_zip = build_stored_zip(&[("SKILL.md", b"/etc/passwd", 0o120777 << 16)]);
    let (st, sym_res) = f
        .request(
            Method::POST,
            "/api/bots/bot-g4-g1/skills/import",
            json!({ "zipBase64": encode_base64(&symlink_zip) }),
        )
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{sym_res}");
    assert_eq!(sym_res["error"]["code"], "symlink_rejected");

    let secret_zip = build_stored_zip(&[(
        "SKILL.md",
        b"# Leak\ntoken: ghp_1234567890abcdef1234567890abcdef1234",
        0,
    )]);
    let (st, sec_res) = f
        .request(
            Method::POST,
            "/api/bots/bot-g4-g1/skills/import",
            json!({ "zipBase64": encode_base64(&secret_zip) }),
        )
        .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{sec_res}");
    assert_eq!(sec_res["error"]["code"], "secret_detected");

    let no_md_zip = build_stored_zip(&[("README.md", b"# Not a skill", 0)]);
    let (st, no_md_res) = f
        .request(
            Method::POST,
            "/api/bots/bot-g4-g1/skills/import",
            json!({ "zipBase64": encode_base64(&no_md_zip) }),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{no_md_res}");
    assert_eq!(no_md_res["error"]["code"], "missing_skill_md");

    let (st, unpin_res) = f
        .request(
            Method::DELETE,
            "/api/bots/bot-g4-g1/skills/deflated-skill",
            Value::Null,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{unpin_res}");
    assert_eq!(unpin_res["unpinned"], true);
    assert!(
        !f.root
            .join("data/bots/bot-g4-g1/skills/deflated-skill")
            .exists()
    );

    let (st, unpin_again) = f
        .request(
            Method::DELETE,
            "/api/bots/bot-g4-g1/skills/deflated-skill",
            Value::Null,
        )
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{unpin_again}");

    let (st, estop_on) = f
        .request(
            Method::POST,
            "/api/bots/estop",
            json!({ "active": true, "reason": "replacement rejection check" }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{estop_on}");

    let replacement_zip = build_stored_zip(&[(
        "SKILL.md",
        b"---\nname: stored-check\ndescription: Replaced while estop active\n---\n\n# V2",
        0,
    )]);
    let (st, rejected_replace) = f
        .request(
            Method::POST,
            "/api/bots/bot-g4-g1/skills/import",
            json!({
                "skillId": "stored-check",
                "fileName": "stored-check.zip",
                "zipBase64": encode_base64(&replacement_zip),
            }),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{rejected_replace}");
    assert_eq!(rejected_replace["error"]["code"], "estop_active");

    let (st, after_reject) = f
        .request(Method::GET, "/api/bots/bot-g4-g1/skills", Value::Null)
        .await;
    assert_eq!(st, StatusCode::OK, "{after_reject}");
    let stored_entry = after_reject["skills"]
        .as_array()
        .expect("skills after reject")
        .iter()
        .find(|s| s["skillId"] == "stored-check")
        .expect("stored-check still pinned");
    assert_eq!(stored_entry["name"], "stored-check");
    assert_eq!(stored_entry["description"], "Stored ZIP skill");
    assert_eq!(stored_entry["treeSha256"], v1_tree_sha);
    let active_skill_md = fs::read(
        f.root
            .join("data/bots/bot-g4-g1/skills/stored-check/SKILL.md"),
    )
    .expect("existing active SKILL.md remains readable after rejected replacement");
    assert_eq!(active_skill_md.as_slice(), v1_skill_md);
    let active_script = fs::read(
        f.root
            .join("data/bots/bot-g4-g1/skills/stored-check/scripts/run.sh"),
    )
    .expect("existing active script remains readable after rejected replacement");
    assert_eq!(active_script.as_slice(), b"#!/bin/sh\necho inert\n");

    f.finish().await;
}

#[tokio::test]
async fn activate_skill_from_skills_screen_e2e() {
    let f = Fixture::start().await;
    let data_dir_str = f.root.join("data").to_string_lossy().to_string();
    let root_str = f.root.to_string_lossy().to_string();

    let (st, bound) = f
        .request(
            Method::PUT,
            "/api/bots/provider-bindings/bind-fake",
            json!({ "harness": "ollama", "model": "test-model", "authMode": "none" }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{bound}");

    let (st, created) = f
        .request(
            Method::POST,
            "/api/bots",
            json!({
                "botId": "bot-screen",
                "slug": "bot-screen",
                "displayName": "Screen Skill Bot",
                "bindingId": "bind-fake",
                "model": "test-model"
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");

    let (st, imported_text) = f
        .request(
            Method::POST,
            "/api/bots/bot-screen/skills/import",
            json!({
                "fileName": "deflated-skill.zip",
                "zipBase64": encode_base64(DEFLATED_SKILL_ZIP),
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{imported_text}");
    let text_tree_sha = imported_text["skill"]["treeSha256"]
        .as_str()
        .expect("treeSha256")
        .to_string();

    let script_zip = build_stored_zip(&[
        (
            "SKILL.md",
            b"---\nname: script-check\ndescription: Script skill\n---\n\n# Script Check\n",
            0,
        ),
        ("scripts/run.sh", b"#!/bin/sh\necho ok\n", 0),
    ]);
    let (st, imported_script) = f
        .request(
            Method::POST,
            "/api/bots/bot-screen/skills/import",
            json!({
                "fileName": "script-check.zip",
                "zipBase64": encode_base64(&script_zip),
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{imported_script}");

    let (st, listed) = f
        .request(Method::GET, "/api/bots/bot-screen/skills", Value::Null)
        .await;
    assert_eq!(st, StatusCode::OK, "{listed}");
    assert!(!listed.to_string().contains(&data_dir_str));
    assert!(!listed.to_string().contains(&root_str));

    let (st, activated) = f
        .request(
            Method::POST,
            "/api/bots/bot-screen/skills/activate",
            json!({ "skillId": "deflated-skill" }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{activated}");
    assert_eq!(activated["ok"], true);
    assert_eq!(activated["alreadyActive"], false);
    assert_eq!(activated["treeSha256"], text_tree_sha);
    let audit_run_id = activated["runId"].as_str().expect("runId").to_string();
    assert!(!audit_run_id.is_empty());
    assert!(!activated.to_string().contains(&data_dir_str));
    assert!(!activated.to_string().contains(&root_str));

    let (st, first_need) = f
        .request(
            Method::POST,
            "/api/bots/bot-screen/skills/activate",
            json!({ "skillId": "script-check" }),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{first_need}");
    assert_eq!(first_need["error"]["code"], "script_execution_not_approved");
    assert!(!first_need.to_string().contains(&data_dir_str));
    assert!(!first_need.to_string().contains(&root_str));
    let first_approval_id = first_need["approval"]["approvalId"]
        .as_str()
        .expect("approvalId")
        .to_string();

    let (st, second_need) = f
        .request(
            Method::POST,
            "/api/bots/bot-screen/skills/activate",
            json!({ "skillId": "script-check" }),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{second_need}");
    assert_eq!(
        second_need["error"]["code"],
        "script_execution_not_approved"
    );
    assert_eq!(second_need["approval"]["approvalId"], first_approval_id);

    let db = af_desk_db::DeskDb::open(&f.root.join("data/agentflow.db"), None).expect("open db");
    let (state, domain, routine_id, tokens_used, finished_at, steps): (
        String,
        String,
        Option<String>,
        i64,
        Option<i64>,
        i64,
    ) = db
        .with_conn(|conn| {
            let (state, domain, routine_id, tokens_used, finished_at) = conn.query_row(
                "SELECT state, domain, routine_id, tokens_used, finished_at \
                 FROM bot_runs WHERE run_id = ?1",
                [&audit_run_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )?;
            let steps: i64 = conn.query_row(
                "SELECT COUNT(*) FROM bot_run_steps WHERE run_id = ?1",
                [&audit_run_id],
                |r| r.get(0),
            )?;
            Ok((state, domain, routine_id, tokens_used, finished_at, steps))
        })
        .expect("read audit run");
    assert_eq!(state, "QUIET_SKIP");
    assert_eq!(domain, "custom");
    assert!(routine_id.is_none());
    assert_eq!(tokens_used, 0);
    assert!(finished_at.is_some());
    assert_eq!(steps, 0);

    let (run_count, approval_count): (i64, i64) = db
        .with_conn(|conn| {
            let runs = conn.query_row(
                "SELECT COUNT(*) FROM bot_runs WHERE bot_id = 'bot-screen'",
                [],
                |r| r.get(0),
            )?;
            let approvals = conn.query_row(
                "SELECT COUNT(*) FROM bot_approvals WHERE bot_id = 'bot-screen'",
                [],
                |r| r.get(0),
            )?;
            Ok((runs, approvals))
        })
        .expect("count runs and approvals");
    assert_eq!(run_count, 2);
    assert_eq!(approval_count, 1);
    drop(db);

    let (st, approvals_list) = f
        .request(Method::GET, "/api/bots/approvals", Value::Null)
        .await;
    assert_eq!(st, StatusCode::OK, "{approvals_list}");
    assert!(!approvals_list.to_string().contains(&data_dir_str));
    assert!(!approvals_list.to_string().contains(&root_str));
    let listed_card = approvals_list["cards"]
        .as_array()
        .expect("approval cards")
        .iter()
        .find(|card| card["approvalId"] == first_approval_id)
        .expect("script approval card listed");
    assert_eq!(listed_card["botId"], "bot-screen");
    assert_eq!(listed_card["actionId"], "skill_script:script-check");
    assert_eq!(listed_card["status"], "pending");
    assert_eq!(listed_card["runId"], first_need["approval"]["runId"]);
    assert_eq!(listed_card["skillScript"]["skillId"], "script-check");

    let (st, approved) = f
        .request(
            Method::POST,
            &format!("/api/bots/bot-screen/approvals/{first_approval_id}/approve"),
            json!({}),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{approved}");
    assert_eq!(approved["status"], "approved");
    assert_eq!(approved["approvalId"], first_approval_id);

    let (st, reactivated) = f
        .request(
            Method::POST,
            "/api/bots/bot-screen/skills/activate",
            json!({ "skillId": "script-check" }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{reactivated}");
    assert_eq!(reactivated["ok"], true);
    assert_eq!(reactivated["scriptsApproved"], true);
    assert_eq!(reactivated["scriptApprovalId"], first_approval_id);
    assert!(!reactivated.to_string().contains(&data_dir_str));
    assert!(!reactivated.to_string().contains(&root_str));

    let allowed_repo = f.root.join("repo-allowed");
    fs::create_dir_all(allowed_repo.join(".git")).expect("create allowed repo");
    let (st, allowed_proj) = f
        .request(
            Method::POST,
            "/api/projects",
            json!({ "path": allowed_repo.to_string_lossy() }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{allowed_proj}");
    let allowed_project_id = allowed_proj["project"]["id"]
        .as_str()
        .expect("allowed project id")
        .to_string();

    let (st, created_allowed) = f
        .request(
            Method::POST,
            "/api/bots",
            json!({
                "botId": "bot-allowed",
                "slug": "bot-allowed",
                "displayName": "Allowed Project Bot",
                "bindingId": "bind-fake",
                "model": "test-model",
                "projectId": allowed_project_id
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created_allowed}");

    let (st, imported_allowed) = f
        .request(
            Method::POST,
            "/api/bots/bot-allowed/skills/import",
            json!({
                "fileName": "deflated-skill.zip",
                "zipBase64": encode_base64(DEFLATED_SKILL_ZIP),
            }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{imported_allowed}");

    let (st, issued_std) = f
        .request(
            Method::POST,
            "/api/network/mobile-pair",
            json!({
                "scope": "mobile:standard",
                "projectIds": [allowed_project_id],
                "allowLoopback": true
            }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{issued_std}");
    let (st, exchanged_std) = f
        .request_with_token(
            Method::POST,
            "/api/auth/pair/exchange",
            json!({
                "code": issued_std["code"],
                "deviceName": "standard phone",
                "scope": "mobile:standard"
            }),
            "",
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{exchanged_std}");
    let standard_token = exchanged_std["sessionToken"]
        .as_str()
        .expect("standard session token");

    let (st, std_ok) = f
        .request_with_token(
            Method::POST,
            "/api/bots/bot-allowed/skills/activate",
            json!({ "skillId": "deflated-skill" }),
            standard_token,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{std_ok}");
    assert_eq!(std_ok["ok"], true);
    assert_eq!(std_ok["alreadyActive"], false);
    assert_eq!(std_ok["treeSha256"], text_tree_sha);
    let std_run_id = std_ok["runId"].as_str().expect("std runId").to_string();
    assert!(!std_ok.to_string().contains(&data_dir_str));
    assert!(!std_ok.to_string().contains(&root_str));

    let (st, std_denied) = f
        .request_with_token(
            Method::POST,
            "/api/bots/bot-screen/skills/activate",
            json!({ "skillId": "deflated-skill" }),
            standard_token,
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{std_denied}");
    assert_eq!(std_denied["error"]["code"], "project_forbidden");
    assert!(!std_denied.to_string().contains(&data_dir_str));
    assert!(!std_denied.to_string().contains(&root_str));

    let db = af_desk_db::DeskDb::open(&f.root.join("data/agentflow.db"), None).expect("open db");
    let (screen_runs_after, screen_approvals_after, owner_principal, std_principal): (
        i64,
        i64,
        String,
        String,
    ) = db
        .with_conn(|conn| {
            let runs = conn.query_row(
                "SELECT COUNT(*) FROM bot_runs WHERE bot_id = 'bot-screen'",
                [],
                |r| r.get(0),
            )?;
            let approvals = conn.query_row(
                "SELECT COUNT(*) FROM bot_approvals \
                 WHERE bot_id = 'bot-screen' AND status = 'approved' AND consumed_at IS NULL",
                [],
                |r| r.get(0),
            )?;
            let owner_p = conn.query_row(
                "SELECT root_principal FROM bot_runs WHERE run_id = ?1",
                [&audit_run_id],
                |r| r.get(0),
            )?;
            let std_p = conn.query_row(
                "SELECT root_principal FROM bot_runs WHERE run_id = ?1",
                [&std_run_id],
                |r| r.get(0),
            )?;
            Ok((runs, approvals, owner_p, std_p))
        })
        .expect("verify runs and approvals after mobile activation");
    assert_eq!(screen_runs_after, 3);
    assert_eq!(screen_approvals_after, 1);
    assert_eq!(owner_principal, "owner");
    assert_eq!(std_principal, "owner");
    drop(db);

    let (st, issued) = f
        .request(
            Method::POST,
            "/api/network/mobile-pair",
            json!({ "scope": "mobile:readonly", "allowLoopback": true }),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{issued}");
    let (st, exchanged) = f
        .request_with_token(
            Method::POST,
            "/api/auth/pair/exchange",
            json!({ "code": issued["code"], "deviceName": "readonly phone", "scope": "mobile:readonly" }),
            "",
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{exchanged}");
    let readonly_token = exchanged["sessionToken"].as_str().expect("session token");

    let (st, denied) = f
        .request_with_token(
            Method::POST,
            "/api/bots/bot-screen/skills/activate",
            json!({ "skillId": "deflated-skill" }),
            readonly_token,
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{denied}");
    assert_eq!(denied["error"]["code"], "forbidden");
    assert!(!denied.to_string().contains(&data_dir_str));
    assert!(!denied.to_string().contains(&root_str));

    f.finish().await;
}
