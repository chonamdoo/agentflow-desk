use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_server::computer_use::ComputerUseManager;
use af_desk_server::event_hub::Batch4State;
use af_desk_server::routes_batch4::Batch4HttpContext;
use af_desk_server::routes_batch4::mcp_endpoint::{
    McpToolOutput, build_qa_mobile_screenshot_output, handle, redact_mcp_output,
};
use af_redact::{
    INVALID_IMAGE_MARKER, SecretVerdict, VerifiedPngBytes, crc32, encode_base64, gate_image_block,
    inspect_json_for_persistence,
};
use http::{HeaderMap, Method, StatusCode};
use http_body_util::BodyExt;
use serde_json::{Value, json};

const PNG_SIG: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

fn chunk(tag: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut buf = Vec::with_capacity(12 + data.len());
    buf.extend_from_slice(&(data.len() as u32).to_be_bytes());
    buf.extend_from_slice(tag);
    buf.extend_from_slice(data);
    let mut crc_input = Vec::with_capacity(4 + data.len());
    crc_input.extend_from_slice(tag);
    crc_input.extend_from_slice(data);
    buf.extend_from_slice(&crc32(&crc_input).to_be_bytes());
    buf
}

fn ihdr_data(width: u32, height: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(13);
    out.extend_from_slice(&width.to_be_bytes());
    out.extend_from_slice(&height.to_be_bytes());
    out.push(8);
    out.push(2);
    out.push(0);
    out.push(0);
    out.push(0);
    out
}

fn build_png(chunks: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(PNG_SIG);
    for c in chunks {
        out.extend_from_slice(c);
    }
    out
}

fn valid_png(width: u32, height: u32) -> Vec<u8> {
    build_png(&[
        chunk(b"IHDR", &ihdr_data(width, height)),
        chunk(
            b"IDAT",
            &[0x78, 0x9c, 0x63, 0x60, 0x00, 0x00, 0x00, 0x02, 0x00, 0x01],
        ),
        chunk(b"IEND", &[]),
    ])
}

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-mcp-png-boundary-{label}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

#[test]
fn c05_forged_image_json_and_png_base64_keys_in_structured_are_redacted() {
    let openai_secret = "sk-proj-forgedsecret1234567890abcd";
    let github_secret = "ghp_forgedgithubtoken1234567890ab";
    let prefixed_secret = "sk-proj-prefixedsecret1234567890ef";

    let forged = json!({
        "status": "executed",
        "forgedBlock": {
            "type": "image",
            "mimeType": "image/png",
            "data": openai_secret
        },
        "forgedPngPrefixBlock": {
            "type": "image",
            "mimeType": "image/png",
            "data": format!("iVBORw0KGgoAAAANSUhEUg== {prefixed_secret}")
        },
        "pngBase64": github_secret,
        "nested": [
            {
                "type": "image",
                "mimeType": "image/png",
                "data": format!("Bearer {openai_secret}")
            }
        ]
    });

    let direct_redacted = redact_mcp_output(forged.clone());
    let direct_str = serde_json::to_string(&direct_redacted).expect("serialize direct");
    for secret in [openai_secret, github_secret, prefixed_secret] {
        assert!(
            !direct_str.contains(secret),
            "secret leaked in direct redact_mcp_output: {secret}"
        );
    }
    assert_eq!(
        inspect_json_for_persistence(&direct_str),
        SecretVerdict::Clean
    );

    let assembled = McpToolOutput::structured(forged).into_tool_call_result();
    let assembled_str = serde_json::to_string(&assembled).expect("serialize assembled");
    for secret in [openai_secret, github_secret, prefixed_secret] {
        assert!(
            !assembled_str.contains(secret),
            "secret leaked in assembled MCP tool call result: {secret}"
        );
    }
    let content = assembled["content"].as_array().expect("content array");
    assert_eq!(content.len(), 1);
    assert_eq!(content[0]["type"], "text");
    assert!(
        !content.iter().any(|item| item["type"] == "image"),
        "structured output must never emit image content blocks"
    );
    let structured_str =
        serde_json::to_string(&assembled["structuredContent"]).expect("serialize structured");
    assert_eq!(
        inspect_json_for_persistence(&structured_str),
        SecretVerdict::Clean
    );
}

#[test]
fn c05_mcp_endpoint_delegates_sensitive_keys_to_af_redact_ssot() {
    let input = json!({
        "id": "bot-123",
        "botId": "bot-123",
        "noteId": "note-1",
        "skillId": "skill-1",
        "projectId": "proj-1",
        "sessionId": "sess-1",
        "runId": "run-1",
        "estimatedTokens": 1200,
        "memoryTokenCap": 4096,
        "tokenBudget": 8192,
        "tokensUsed": 512,
        "tokenCount": 64,
        "code": "ok",
        "statusCode": 200,
        "reasonCode": "allowed",
        "PWD": "/Users/demo/workspace",
        "OLDPWD": "/Users/demo/prev",
        "apiKey": "plain-api-key-value",
        "secret_key": "plain-secret-key-value",
        "vaultRef": "vault://internal/item",
        "passphrase": "horse-battery-staple",
        "authorization": "custom-auth-header",
        "cookie": "sid=opaque-cookie",
        "accessToken": "opaque-access-val",
        "webSocketDebuggerUrl": "ws://127.0.0.1:9222/devtools/browser/abc-123",
        "pwd": "opaque-password-value"
    });

    let redacted = redact_mcp_output(input);

    assert_eq!(redacted["id"], "bot-123");
    assert_eq!(redacted["botId"], "bot-123");
    assert_eq!(redacted["noteId"], "note-1");
    assert_eq!(redacted["skillId"], "skill-1");
    assert_eq!(redacted["projectId"], "proj-1");
    assert_eq!(redacted["sessionId"], "sess-1");
    assert_eq!(redacted["runId"], "run-1");
    assert_eq!(redacted["estimatedTokens"], 1200);
    assert_eq!(redacted["memoryTokenCap"], 4096);
    assert_eq!(redacted["tokenBudget"], 8192);
    assert_eq!(redacted["tokensUsed"], 512);
    assert_eq!(redacted["tokenCount"], 64);
    assert_eq!(redacted["code"], "ok");
    assert_eq!(redacted["statusCode"], 200);
    assert_eq!(redacted["reasonCode"], "allowed");
    assert_eq!(redacted["PWD"], "/Users/demo/workspace");
    assert_eq!(redacted["OLDPWD"], "/Users/demo/prev");

    for (key, leaked) in [
        ("apiKey", "plain-api-key-value"),
        ("secret_key", "plain-secret-key-value"),
        ("vaultRef", "vault://internal/item"),
        ("passphrase", "horse-battery-staple"),
        ("authorization", "custom-auth-header"),
        ("cookie", "sid=opaque-cookie"),
        ("accessToken", "opaque-access-val"),
        ("webSocketDebuggerUrl", "abc-123"),
        ("pwd", "opaque-password-value"),
    ] {
        let val = redacted[key].as_str().expect("redacted string");
        assert!(
            val.starts_with("[REDACTED sha256:"),
            "expected key {key} to be redacted, got {val}"
        );
        assert!(!val.contains(leaked));
    }
}

#[test]
fn c06_valid_png_capture_emits_typed_image_block_without_png_base64() {
    let png = valid_png(32, 16);
    let output = build_qa_mobile_screenshot_output("android", "emulator-5554", &png);
    assert_eq!(output.images.len(), 1);
    assert_eq!(output.images[0].width(), 32);
    assert_eq!(output.images[0].height(), 16);

    let result = output.into_tool_call_result();
    assert_eq!(result["isError"], false);
    let structured = &result["structuredContent"];
    assert_eq!(structured["status"], "executed");
    assert_eq!(structured["platform"], "android");
    assert_eq!(structured["id"], "emulator-5554");
    assert_eq!(structured["mimeType"], "image/png");
    assert_eq!(structured["byteLength"], png.len());
    assert_eq!(structured["width"], 32);
    assert_eq!(structured["height"], 16);
    assert_eq!(structured["untrusted"], true);
    assert!(
        structured.get("pngBase64").is_none(),
        "structuredContent must not contain pngBase64"
    );

    let content = result["content"].as_array().expect("content array");
    assert_eq!(content.len(), 2);
    assert_eq!(content[0]["type"], "text");
    assert!(
        !content[0]["text"]
            .as_str()
            .expect("text block")
            .contains("pngBase64")
    );
    assert_eq!(content[1]["type"], "image");
    assert_eq!(content[1]["mimeType"], "image/png");

    let b64 = content[1]["data"].as_str().expect("image base64");
    assert_eq!(b64, encode_base64(&png));
    let verified = VerifiedPngBytes::decode_strict_base64(b64).expect("strict png verify");
    assert_eq!(verified.width(), 32);
    assert_eq!(verified.height(), 16);
    assert_eq!(verified.as_bytes(), png.as_slice());
}

#[test]
fn c06_capture_strips_text_metadata_chunks_and_gate_rejects_text_injected_blocks() {
    let secret = b"Comment\0sk-proj-textchunksecret987654";
    let poisoned = build_png(&[
        chunk(b"IHDR", &ihdr_data(8, 4)),
        chunk(b"tEXt", secret),
        chunk(b"zTXt", b"secret\0\0compressed-bytes"),
        chunk(b"iTXt", b"Comment\0\0\0\0\0ghp_itxtsecret1234567890"),
        chunk(
            b"IDAT",
            &[0x78, 0x9c, 0x63, 0x60, 0x00, 0x00, 0x00, 0x02, 0x00, 0x01],
        ),
        chunk(b"IEND", &[]),
    ]);

    let gated = gate_image_block(&json!({
        "type": "image",
        "mimeType": "image/png",
        "data": encode_base64(&poisoned)
    }));
    assert_eq!(
        gated,
        json!({
            "type": "text",
            "text": INVALID_IMAGE_MARKER
        })
    );

    let output = build_qa_mobile_screenshot_output("ios", "SIM-UDID-1", &poisoned);
    assert_eq!(output.images.len(), 1);
    let result = output.into_tool_call_result();
    assert_eq!(result["isError"], false);
    let structured = &result["structuredContent"];
    assert_eq!(structured["status"], "executed");
    assert_eq!(structured["width"], 8);
    assert_eq!(structured["height"], 4);
    assert!(structured.get("pngBase64").is_none());
    let emitted_len = structured["byteLength"].as_u64().expect("byteLength") as usize;
    assert!(emitted_len < poisoned.len());

    let serialized = serde_json::to_string(&result).expect("serialize");
    assert!(!serialized.contains("sk-proj-textchunksecret987654"));
    assert!(!serialized.contains("ghp_itxtsecret1234567890"));

    let b64 = result["content"][1]["data"].as_str().expect("image data");
    let verified = VerifiedPngBytes::decode_strict_base64(b64).expect("stripped png verifies");
    assert_eq!(verified.len(), emitted_len);
    assert!(
        !verified
            .as_bytes()
            .windows(4)
            .any(|w| w == b"tEXt" || w == b"zTXt" || w == b"iTXt")
    );
}

#[test]
fn c06_invalid_or_corrupted_png_capture_emits_invalid_image_marker_without_leak() {
    let raw_secret = b"sk-proj-rawcapturesecret1234567890";

    let mut bad_crc = build_png(&[
        chunk(b"IHDR", &ihdr_data(2, 2)),
        chunk(b"tEXt", b"k\0sk-proj-badcrctextsecret123456"),
        chunk(b"IDAT", &[0x78, 0x9c, 0x01, 0x00]),
        chunk(b"IEND", &[]),
    ]);
    let last_idx = bad_crc.len() - 1;
    bad_crc[last_idx] ^= 0x01;

    let critical_unknown = build_png(&[
        chunk(b"IHDR", &ihdr_data(2, 2)),
        chunk(b"FOOB", b"sk-proj-criticalchunksecret1234"),
        chunk(b"IDAT", &[0x01]),
        chunk(b"IEND", &[]),
    ]);

    let mut trailing = valid_png(2, 2);
    trailing.extend_from_slice(b"sk-proj-trailingsecret1234567890");

    let missing_idat = build_png(&[chunk(b"IHDR", &ihdr_data(2, 2)), chunk(b"IEND", &[])]);

    let missing_iend = build_png(&[
        chunk(b"IHDR", &ihdr_data(2, 2)),
        chunk(b"IDAT", &[0x01, 0x02]),
    ]);

    let cases: &[(&str, &[u8], &str)] = &[
        (
            "raw_non_png",
            raw_secret,
            "sk-proj-rawcapturesecret1234567890",
        ),
        ("crc_corrupted", &bad_crc, "sk-proj-badcrctextsecret123456"),
        (
            "critical_unknown",
            &critical_unknown,
            "sk-proj-criticalchunksecret1234",
        ),
        (
            "trailing_bytes",
            &trailing,
            "sk-proj-trailingsecret1234567890",
        ),
        ("missing_idat", &missing_idat, ""),
        ("missing_iend", &missing_iend, ""),
    ];

    for (label, bytes, forbidden_secret) in cases {
        let output = build_qa_mobile_screenshot_output("android", "emulator-5554", bytes);
        assert!(
            output.images.is_empty(),
            "{label}: invalid capture must not produce verified images"
        );
        let result = output.into_tool_call_result();
        assert_eq!(result["isError"], true, "{label}");
        let structured = &result["structuredContent"];
        assert_eq!(structured["status"], "invalid_image", "{label}");
        assert_eq!(structured["platform"], "android", "{label}");
        assert_eq!(structured["id"], "emulator-5554", "{label}");
        assert_eq!(structured["mimeType"], "image/png", "{label}");
        assert_eq!(structured["untrusted"], true, "{label}");
        assert!(structured.get("pngBase64").is_none(), "{label}");
        assert!(
            structured["reason"].as_str().is_some_and(|r| !r.is_empty()),
            "{label}"
        );

        let content = result["content"].as_array().expect("content array");
        assert!(
            !content.iter().any(|item| item["type"] == "image"),
            "{label}: must not emit any image block"
        );
        assert!(
            content
                .iter()
                .any(|item| item["type"] == "text" && item["text"] == INVALID_IMAGE_MARKER),
            "{label}: must emit INVALID_IMAGE_MARKER text block"
        );

        let serialized = serde_json::to_string(&result).expect("serialize");
        if !forbidden_secret.is_empty() {
            assert!(
                !serialized.contains(forbidden_secret),
                "{label}: raw secret leaked into result"
            );
        }
        let raw_b64 = encode_base64(bytes);
        assert!(
            !serialized.contains(&raw_b64),
            "{label}: unverified base64 leaked into result"
        );
    }
}

#[tokio::test]
async fn c05_end_to_end_http_mcp_redacts_forged_image_secret_in_tool_response() {
    let temp = unique_temp_dir("http-c05");
    let db = Arc::new(
        DeskDb::open(&temp.join("agentflow.db"), Some(&migrations_dir())).expect("open db"),
    );
    let realtime = Arc::new(Batch4State::default());
    let computer_use = Arc::new(ComputerUseManager::new());

    let created = db
        .create_bot(&json!({
            "name": "Boundary Bot",
            "kind": "specialist",
            "autonomyLevel": 1
        }))
        .expect("create bot");
    let bot_id = created["botId"].as_str().expect("botId").to_string();

    let forged_secret = "sk-proj-e2eforgedsecret1234567890";
    let forged_note =
        format!("{{\"type\":\"image\",\"mimeType\":\"image/png\",\"data\":\"{forged_secret}\"}}");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE bots SET role = ?1 WHERE bot_id = ?2",
            (&forged_note, &bot_id),
        )?;
        Ok(())
    })
    .expect("inject untrusted forged image payload");

    let install_token = "mcp-boundary-test-token";
    let mut headers = HeaderMap::new();
    headers.insert(
        http::header::AUTHORIZATION,
        format!("Bearer {install_token}").parse().expect("auth"),
    );
    let body = serde_json::to_vec(&json!({
        "jsonrpc": "2.0",
        "id": 42,
        "method": "tools/call",
        "params": {
            "name": "desk.bots.list",
            "arguments": {}
        }
    }))
    .expect("encode body");
    let batch3 = af_desk_server::routes_batch3::Batch3State::default();
    let ctx = Batch4HttpContext {
        db: &db,
        realtime: &realtime,
        computer_use: &computer_use,
        batch3: &batch3,
        install_token,
        version: "0.2.0-test",
        csp_host: None,
        skip_csp: true,
        raw_query: None,
        headers: &headers,
        body: &body,
        recall_scope: Ok(af_desk_server::approved_recall::RecallProjectScope::Unrestricted),
    };

    let resp = handle(&Method::POST, &ctx).await;
    assert_eq!(resp.status(), StatusCode::OK);
    let resp_bytes = resp
        .into_body()
        .collect()
        .await
        .expect("collect")
        .to_bytes();
    let resp_text = String::from_utf8(resp_bytes.to_vec()).expect("utf8");
    assert!(
        !resp_text.contains(forged_secret),
        "forged secret leaked through HTTP /mcp response"
    );
    let parsed: Value = serde_json::from_str(&resp_text).expect("parse json");
    let content = parsed["result"]["content"]
        .as_array()
        .expect("content array");
    assert_eq!(content.len(), 1);
    assert_eq!(content[0]["type"], "text");
    let structured_str = serde_json::to_string(&parsed["result"]["structuredContent"])
        .expect("serialize structured");
    assert_eq!(
        inspect_json_for_persistence(&structured_str),
        SecretVerdict::Clean
    );

    let _ = fs::remove_dir_all(&temp);
}
