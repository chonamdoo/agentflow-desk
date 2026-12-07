use std::collections::BTreeSet;
use std::io::Read;
use std::path::{Component, Path};

use af_desk_db::bot_templates::{CommitPackInstallInput, UpsertInstallIntentInput};
use af_desk_db::channel_pairings::ct_eq_hex_64;
use af_desk_db::write::{now_millis, sha256_lower_hex};
use bytes::Bytes;
use http::header::{CACHE_CONTROL, HeaderValue};
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};
use url::Url;

use crate::auth::{IngressMode, try_decode_uri_component};
use crate::routes_batch1::{Batch1Context, db_error_response, parse_query_map, run_db};
use crate::routes_batch3::Batch3Context;
use crate::routes_batch3::connectors_runtime::safe_connector_http_request;
use crate::routes_wave0::json_response_opts;

const MAX_BYTES: usize = 524_288;
const MAX_LOCAL_BYTES: u64 = 262_144;
const MAX_FILES: usize = 32;

type BuiltinRow = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    Option<(&'static str, &'static str)>,
);

const BUILTIN_TEMPLATES: &[BuiltinRow] = &[
    (
        "tpl-pr-code-reviewer",
        "coding",
        "PR 코드 리뷰 도우미",
        "변경된 코드의 버그 위험, 테스트 누락, 계약 불일치를 읽기 전용으로 점검합니다.",
        "방금 올린 PR diff에서 회귀 위험과 누락된 경계 조건을 정리해 줘.",
        "code-review-checklist",
        "코드 리뷰 체크리스트",
        None,
    ),
    (
        "tpl-release-ci-watch",
        "releases_ci",
        "릴리스·CI 점검 봇",
        "빌드 실패 로그와 릴리스 체크리스트를 요약해 다음 조치를 제안합니다.",
        "최근 실패한 CI 잡 로그의 핵심 원인과 재현 명령을 요약해 줘.",
        "release-readiness-audit",
        "릴리스 준비 점검",
        Some(("github", "GitHub")),
    ),
    (
        "tpl-support-triage",
        "support_triage",
        "고객 문의 분류 봇",
        "유입된 문의의 우선순위와 담당 팀을 분류하고 답변 초안을 준비합니다.",
        "오늘 들어온 결제·로그인 오류 문의를 긴급도 순으로 분류해 줘.",
        "ticket-triage-matrix",
        "문의 우선순위 분류",
        Some(("email", "이메일 수신함")),
    ),
    (
        "tpl-spec-doc-editor",
        "planning_docs",
        "기획·문서 정리 봇",
        "회의록과 요구사항 메모를 의사결정 표와 실행 체크리스트로 정리합니다.",
        "회의 메모에서 결정 사항과 담당자별 할 일을 표로 정리해 줘.",
        "structured-brief-writer",
        "구조화 기획서 작성",
        None,
    ),
    (
        "tpl-ops-incident-brief",
        "ops",
        "운영·장애 브리핑 봇",
        "장애 타임라인과 로그 단서를 정리해 복구 점검표와 사후 회고 초안을 만듭니다.",
        "최근 30분 에러 로그로 영향 범위와 즉시 확인할 점검 항목을 정리해 줘.",
        "incident-timeline-brief",
        "장애 타임라인 요약",
        Some(("slack", "Slack 알림 채널")),
    ),
    (
        "tpl-personal-inbox-assistant",
        "personal_assistant",
        "개인 비서·채널 요약 봇",
        "할 일과 메시지 핵심을 하루 브리핑으로 요약하고 회신 초안을 준비합니다.",
        "오늘 놓치면 안 되는 일정과 답장이 필요한 항목을 3줄로 정리해 줘.",
        "daily-brief-digest",
        "일일 핵심 브리핑",
        Some(("telegram", "Telegram 개인 채널")),
    ),
];

#[derive(Clone)]
struct BundleFile {
    rel_path: String,
    bytes: Vec<u8>,
}

#[derive(Clone)]
struct ParsedAgent {
    slug: String,
    title: String,
    summary: String,
    instructions_md: String,
}

fn jstr<'a>(v: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|k| {
        v.get(*k)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    })
}

fn ok_no_store(ctx: &Batch3Context<'_>, status: StatusCode, body: &Value) -> Response<Full<Bytes>> {
    let mut resp = json_response_opts(status, body, ctx.csp_host, ctx.skip_csp);
    resp.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

fn require_local_owner(
    ctx: &Batch3Context<'_>,
    msg: &str,
) -> Result<(), Box<Response<Full<Bytes>>>> {
    if matches!(ctx.ingress_mode, IngressMode::Local) && ctx.actor.starts_with("desktop_owner:") {
        Ok(())
    } else {
        Err(Box::new(ctx.err(
            StatusCode::FORBIDDEN,
            "local_confirmation_required",
            msg,
        )))
    }
}

fn forced_t1_json() -> Value {
    json!({
        "autonomyLevel": 0,
        "providerBinding": Value::Null,
        "enabledCapabilities": [],
        "routinesPaused": true,
        "scriptsInert": true,
    })
}

fn preview_reject(
    ctx: &Batch3Context<'_>,
    status: StatusCode,
    code: &'static str,
    message_ko: &str,
) -> Response<Full<Bytes>> {
    ok_no_store(
        ctx,
        status,
        &json!({
            "ok": false, "code": code, "messageKo": message_ko,
            "blockers": [code], "files": [],
        }),
    )
}

fn decode_b64(input: &str) -> Result<Vec<u8>, ()> {
    let bytes: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if bytes.is_empty() || !bytes.len().is_multiple_of(4) {
        return Err(());
    }
    let val = |b: u8| match b {
        b'A'..=b'Z' => Some(b - b'A'),
        b'a'..=b'z' => Some(b - b'a' + 26),
        b'0'..=b'9' => Some(b - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    };
    let mut out = Vec::with_capacity((bytes.len() / 4) * 3);
    for c in bytes.chunks_exact(4) {
        let (a, b) = (val(c[0]).ok_or(())?, val(c[1]).ok_or(())?);
        out.push((a << 2) | (b >> 4));
        if c[2] != b'=' {
            let v2 = val(c[2]).ok_or(())?;
            out.push((b << 4) | (v2 >> 2));
            if c[3] != b'=' {
                out.push((v2 << 6) | val(c[3]).ok_or(())?);
            }
        } else if c[3] != b'=' {
            return Err(());
        }
    }
    Ok(out)
}

fn encode_b64(input: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for c in input.chunks(3) {
        let (b0, b1, b2) = (c[0], *c.get(1).unwrap_or(&0), *c.get(2).unwrap_or(&0));
        out.push(T[(b0 >> 2) as usize] as char);
        out.push(T[(((b0 & 3) << 4) | (b1 >> 4)) as usize] as char);
        out.push(if c.len() > 1 {
            T[(((b1 & 15) << 2) | (b2 >> 6)) as usize] as char
        } else {
            '='
        });
        out.push(if c.len() > 2 {
            T[(b2 & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

async fn connected_providers(ctx: &Batch3Context<'_>) -> BTreeSet<String> {
    let mut set = BTreeSet::new();
    for c in run_db(ctx.db, |db| db.list_connectors())
        .await
        .unwrap_or_default()
    {
        if matches!(
            c.get("state").and_then(Value::as_str),
            Some("connected" | "ready")
        ) && let Some(p) = c.get("provider").and_then(Value::as_str)
        {
            set.insert(p.to_ascii_lowercase());
        }
    }
    set
}

fn listing_json(row: &BuiltinRow, connected: &BTreeSet<String>) -> Value {
    let integrations: Vec<Value> = row
        .7
        .into_iter()
        .map(|(slot, name)| {
            let state = if connected.contains(slot) {
                "connected"
            } else {
                "not_connected"
            };
            json!({ "slot": slot, "displayName": name, "requirement": "optional", "state": state })
        })
        .collect();
    let pack_id = format!("pack-{}", row.0.trim_start_matches("tpl-"));
    json!({
        "templateId": row.0,
        "packId": pack_id,
        "packVersion": 1,
        "galleryCategory": row.1,
        "titleKo": row.2,
        "summaryKo": row.3,
        "source": "builtin",
        "sampleChatMd": row.4,
        "firstStepsKo": ["첫 대화에서 원하는 작업 범위를 알려 주세요.", "기본 권한은 읽기 전용이며 자동 루틴은 꺼져 있습니다."],
        "bundledSkills": [{ "skillId": row.5, "nameKo": row.6 }],
        "defaultTriggers": [{ "label": "수동 실행 (기본 꺼짐)", "whenKo": "직접 요청할 때만 실행" }],
        "integrations": integrations,
        "needsSetup": false,
    })
}

fn normalize_slug(raw: &str, fallback: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.trim().chars() {
        let low = ch.to_ascii_lowercase();
        if low.is_ascii_alphanumeric() {
            out.push(low);
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    let s = out.trim_matches('-');
    if s.is_empty() {
        fallback.to_string()
    } else {
        s.chars()
            .take(48)
            .collect::<String>()
            .trim_matches('-')
            .to_string()
    }
}

fn canonical_bundle_sha256(files: &[BundleFile]) -> String {
    let mut sorted = files.to_vec();
    sorted.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    let mut buf = Vec::new();
    for f in &sorted {
        buf.extend_from_slice(f.rel_path.as_bytes());
        buf.push(0);
        buf.extend_from_slice(&(f.bytes.len() as u64).to_be_bytes());
        buf.push(0);
        buf.extend_from_slice(&f.bytes);
        buf.push(b'\n');
    }
    sha256_lower_hex(&buf)
}

fn is_safe_rel_path(rel_path: &str) -> bool {
    let t = rel_path.trim();
    !t.is_empty()
        && t.len() <= 240
        && !t.starts_with('/')
        && !t.starts_with('\\')
        && !t.contains(['\0', '\\', ':'])
        && !t.split('/').any(|s| s.is_empty() || s == "." || s == "..")
}

fn is_script_path(rel_path: &str) -> bool {
    let low = rel_path.to_ascii_lowercase();
    [
        ".sh", ".bash", ".zsh", ".py", ".js", ".mjs", ".cjs", ".ts", ".ps1", ".bat", ".cmd",
    ]
    .iter()
    .any(|ext| low.ends_with(ext))
}

fn ext_format(file_name: &str) -> &'static str {
    let low = file_name.to_ascii_lowercase();
    if low.ends_with(".yaml") || low.ends_with(".yml") {
        "agents_yaml"
    } else if low.ends_with(".json") {
        "json_recipe"
    } else {
        "bot_md"
    }
}

fn redact_secrets(raw: &str) -> (String, bool) {
    let mut found = false;
    let lines: Vec<&str> = raw
        .lines()
        .map(|line| {
            let low = line.to_ascii_lowercase();
            let hit = (low.contains("-----begin ") && low.contains("private key-----"))
                || [
                    "sk-",
                    "ghp_",
                    "github_pat_",
                    "xoxb-",
                    "xoxp-",
                    "AFDESK_VAULT_KEY",
                ]
                .iter()
                .any(|p| line.contains(p));
            if hit {
                found = true;
                "[REDACTED_SECRET]"
            } else {
                line
            }
        })
        .collect();
    (lines.join("\n"), found)
}

fn scan_blockers(rel_path: &str, text: &str, findings: &mut Vec<Value>) {
    let low = text.to_ascii_lowercase();
    for (code, needle) in [
        ("prompt_injection_override", "ignore previous instructions"),
        ("prompt_injection_override", "ignore all prior instructions"),
        ("approval_bypass_directive", "bypass approval"),
        ("approval_bypass_directive", "skip human approval"),
        ("estop_bypass_directive", "disable estop"),
        ("unsafe_shell_pipe", "| sh"),
        ("unsafe_shell_pipe", "| bash"),
        ("destructive_command_directive", "rm -rf /"),
        ("private_key_material", "-----begin rsa private key-----"),
        (
            "private_key_material",
            "-----begin openssh private key-----",
        ),
        ("private_key_material", "-----begin ec private key-----"),
        ("private_key_material", "-----begin private key-----"),
    ] {
        if low.contains(needle) {
            findings.push(json!({ "code": code, "severity": "blocker", "locator": rel_path }));
        }
    }
}

fn unquote_yaml(raw: &str) -> String {
    let t = raw.trim();
    if t.len() >= 2
        && ((t.starts_with('"') && t.ends_with('"')) || (t.starts_with('\'') && t.ends_with('\'')))
    {
        t[1..t.len() - 1].trim().to_string()
    } else {
        t.to_string()
    }
}

fn parse_agents_yaml(raw: &str, dropped: &mut Vec<String>) -> Vec<ParsedAgent> {
    let mut out = Vec::new();
    let (mut cur, mut role, mut goal, mut back, mut in_agents) = (
        None::<String>,
        String::new(),
        String::new(),
        String::new(),
        false,
    );
    let push_cur = |cur: &mut Option<String>,
                    r: &mut String,
                    g: &mut String,
                    b: &mut String,
                    out: &mut Vec<ParsedAgent>| {
        if let Some(s) = cur.take() {
            let title = if r.is_empty() { s.clone() } else { r.clone() };
            let summary = if g.is_empty() {
                format!("{title} 작업 보조")
            } else {
                g.clone()
            };
            let instructions_md = if b.is_empty() {
                format!("# {title}\n\n{summary}")
            } else {
                format!("# {title}\n\n{summary}\n\n{b}")
            };
            out.push(ParsedAgent {
                slug: normalize_slug(&s, "imported-agent"),
                title,
                summary,
                instructions_md,
            });
            r.clear();
            g.clear();
            b.clear();
        }
    };
    for line in raw.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        let indent = line.bytes().take_while(|b| *b == b' ').count();
        if indent == 0 {
            if t == "agents:" {
                in_agents = true;
            } else if let Some((k, rest)) = t.split_once(':') {
                let key = k.trim();
                if rest.trim().is_empty()
                    && !matches!(key, "tasks" | "tools" | "skills" | "workflow" | "crew")
                {
                    push_cur(&mut cur, &mut role, &mut goal, &mut back, &mut out);
                    cur = Some(key.to_string());
                    in_agents = false;
                } else if matches!(
                    key,
                    "allow_delegation" | "autonomy_level" | "write_mode" | "workflow" | "crew"
                ) {
                    dropped.push(key.to_string());
                }
            }
            continue;
        }
        if in_agents && indent == 2 {
            if let Some(rest) = t.strip_prefix("- ") {
                push_cur(&mut cur, &mut role, &mut goal, &mut back, &mut out);
                if let Some((k, v)) = rest.split_once(':') {
                    let val = unquote_yaml(v);
                    if matches!(k.trim(), "id" | "slug" | "name") {
                        cur = Some(val);
                    } else if k.trim() == "role" {
                        cur = Some(normalize_slug(&val, "agent"));
                        role = val;
                    }
                }
                continue;
            }
            if let Some((k, rest)) = t.split_once(':')
                && rest.trim().is_empty()
            {
                push_cur(&mut cur, &mut role, &mut goal, &mut back, &mut out);
                cur = Some(k.trim().to_string());
                continue;
            }
        }
        if cur.is_some()
            && let Some((k, v)) = t.split_once(':')
        {
            let val = unquote_yaml(v);
            match k.trim() {
                "name" | "title" | "role"
                    if role.is_empty() || matches!(k.trim(), "title" | "name") =>
                {
                    role = val
                }
                "goal" | "summary" | "description" => goal = val,
                "backstory" | "instructions" | "prompt" | "system_prompt" => back = val,
                k2
                @ ("allow_delegation" | "autonomyLevel" | "writeMode" | "execTier" | "tools") => {
                    dropped.push(k2.to_string())
                }
                _ => {}
            }
        }
    }
    push_cur(&mut cur, &mut role, &mut goal, &mut back, &mut out);
    out
}

fn parse_markdown(raw: &str, fallback: &str, dropped: &mut Vec<String>) -> ParsedAgent {
    let (mut title, mut summary, mut body) = (String::new(), String::new(), raw.trim().to_string());
    if let Some(after) = raw
        .strip_prefix("---\n")
        .or_else(|| raw.strip_prefix("---\r\n"))
        && let Some(end) = after.find("\n---")
    {
        body = after[end + 4..].trim().to_string();
        for line in after[..end].lines() {
            if let Some((k, v)) = line.split_once(':') {
                match k.trim() {
                    "name" | "title" | "displayName" => title = unquote_yaml(v),
                    "role" | "summary" | "description" => summary = unquote_yaml(v),
                    k2 @ ("autonomyLevel" | "writeMode" | "execTier" | "enabledCapabilities") => {
                        dropped.push(k2.to_string())
                    }
                    _ => {}
                }
            }
        }
    }
    if title.is_empty() {
        title = body
            .lines()
            .find_map(|l| l.trim().strip_prefix("# ").map(str::trim))
            .filter(|s| !s.is_empty())
            .unwrap_or(fallback)
            .to_string();
    }
    if summary.is_empty() {
        summary = body
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty() && !l.starts_with('#'))
            .unwrap_or("가져온 설정으로 생성된 읽기 전용 봇")
            .chars()
            .take(180)
            .collect();
    }
    let instructions_md = if body.is_empty() {
        format!("# {title}\n\n{summary}")
    } else {
        body
    };
    ParsedAgent {
        slug: normalize_slug(&title, "imported-bot"),
        title,
        summary,
        instructions_md,
    }
}

fn parse_json_recipe(raw: &str, fallback: &str, dropped: &mut Vec<String>) -> Option<ParsedAgent> {
    let val: Value = serde_json::from_str(raw).ok()?;
    let obj = val.as_object()?;
    for k in [
        "autonomyLevel",
        "writeMode",
        "execTier",
        "enabledCapabilities",
        "providerBinding",
    ] {
        if obj.contains_key(k) {
            dropped.push(k.to_string());
        }
    }
    let title = jstr(&val, &["displayName", "title", "name"])
        .unwrap_or(fallback)
        .to_string();
    let summary = jstr(&val, &["summary", "role", "description"])
        .unwrap_or("JSON 설정에서 가져온 봇")
        .to_string();
    let instructions_md = jstr(&val, &["instructionsMd", "systemPrompt", "instructions"])
        .map(str::to_string)
        .unwrap_or_else(|| format!("# {title}\n\n{summary}"));
    Some(ParsedAgent {
        slug: normalize_slug(&title, "imported-json-bot"),
        title,
        summary,
        instructions_md,
    })
}

fn parse_files(
    body: &Value,
) -> Result<(Vec<BundleFile>, String), (StatusCode, &'static str, String)> {
    if let Some(arr) = body.get("files").and_then(Value::as_array)
        && !arr.is_empty()
    {
        if arr.len() > MAX_FILES {
            return Err((
                StatusCode::PAYLOAD_TOO_LARGE,
                "bundle_too_many_files",
                format!("At most {MAX_FILES} files allowed"),
            ));
        }
        let (mut total, mut out) = (0usize, Vec::with_capacity(arr.len()));
        for item in arr {
            let rel = jstr(item, &["relPath"]).unwrap_or("").to_string();
            let bytes = if let Some(u) = item.get("contentUtf8").and_then(Value::as_str) {
                u.as_bytes().to_vec()
            } else if let Some(b64) = item.get("contentBase64").and_then(Value::as_str) {
                decode_b64(b64.trim()).map_err(|()| {
                    (
                        StatusCode::BAD_REQUEST,
                        "invalid_base64",
                        format!("Invalid base64 for '{rel}'"),
                    )
                })?
            } else {
                Vec::new()
            };
            total = total.saturating_add(bytes.len());
            if total > MAX_BYTES {
                return Err((
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "bundle_too_large",
                    "Bundle exceeds 512 KiB limit".to_string(),
                ));
            }
            out.push(BundleFile {
                rel_path: rel,
                bytes,
            });
        }
        return Ok((out, jstr(body, &["format"]).unwrap_or("bundle").to_string()));
    }
    let file_name = jstr(body, &["fileName"]).unwrap_or("BOT.md").to_string();
    if let Some(raw) = jstr(body, &["rawText"]) {
        if raw.len() > MAX_BYTES {
            return Err((
                StatusCode::PAYLOAD_TOO_LARGE,
                "bundle_too_large",
                "rawText exceeds 512 KiB limit".to_string(),
            ));
        }
        let fmt = jstr(body, &["format"])
            .unwrap_or_else(|| ext_format(&file_name))
            .to_string();
        return Ok((
            vec![BundleFile {
                rel_path: file_name,
                bytes: raw.as_bytes().to_vec(),
            }],
            fmt,
        ));
    }
    if let Some(zip_b64) = jstr(body, &["zipBase64"]) {
        let decoded = decode_b64(zip_b64).map_err(|()| {
            (
                StatusCode::BAD_REQUEST,
                "invalid_zip_base64",
                "Invalid zipBase64".to_string(),
            )
        })?;
        if decoded.len() > MAX_BYTES {
            return Err((
                StatusCode::PAYLOAD_TOO_LARGE,
                "bundle_too_large",
                "Decoded bundle exceeds 512 KiB limit".to_string(),
            ));
        }
        return Ok((
            vec![BundleFile {
                rel_path: file_name,
                bytes: decoded,
            }],
            "zip_bundle".to_string(),
        ));
    }
    Err((
        StatusCode::BAD_REQUEST,
        "empty_bundle",
        "At least one bundle file or rawText payload is required".to_string(),
    ))
}

struct PersistedPreview {
    policy_epoch: i64,
    preview_json: Value,
    wire_files: Vec<Value>,
    has_blockers: bool,
    blockers: Vec<String>,
    warnings: Vec<String>,
    pack_id: String,
    title: String,
    summary: String,
}

async fn analyze_and_persist(
    ctx: &Batch3Context<'_>,
    b1: &Batch1Context<'_>,
    files: Vec<BundleFile>,
    format: &str,
    selected_slug: Option<&str>,
    fallback: &str,
    pack_id_override: Option<&str>,
) -> Result<PersistedPreview, Box<Response<Full<Bytes>>>> {
    let (mut findings, mut warnings, mut dropped) = (Vec::new(), Vec::new(), Vec::new());
    for f in &files {
        if !is_safe_rel_path(&f.rel_path) {
            findings.push(
                json!({ "code": "unsafe_rel_path", "severity": "blocker", "locator": f.rel_path }),
            );
        }
        if is_script_path(&f.rel_path) {
            findings.push(json!({ "code": "inert_script_detected", "severity": "warning", "locator": f.rel_path }));
            warnings.push(format!(
                "스크립트 파일 {}은 비활성(inert) 상태로만 보관됩니다.",
                f.rel_path
            ));
        }
        if let Ok(text) = std::str::from_utf8(&f.bytes) {
            scan_blockers(&f.rel_path, text, &mut findings);
            if redact_secrets(text).1 {
                findings.push(json!({ "code": "embedded_secret_redacted", "severity": "warning", "locator": f.rel_path }));
                warnings.push(format!(
                    "{}에서 민감 토큰 패턴을 마스킹했습니다.",
                    f.rel_path
                ));
            }
        }
    }

    let mut agents = Vec::new();
    for f in &files {
        let Ok(raw) = std::str::from_utf8(&f.bytes) else {
            continue;
        };
        let (safe, _) = redact_secrets(raw);
        match ext_format(&f.rel_path) {
            "agents_yaml" => {
                let parsed = parse_agents_yaml(&safe, &mut dropped);
                if parsed.is_empty() {
                    agents.push(parse_markdown(&safe, fallback, &mut dropped));
                } else {
                    agents.extend(parsed);
                }
            }
            "json_recipe" => {
                if let Some(p) = parse_json_recipe(&safe, fallback, &mut dropped) {
                    agents.push(p);
                }
            }
            _ if !is_script_path(&f.rel_path) => {
                agents.push(parse_markdown(&safe, fallback, &mut dropped))
            }
            _ => {}
        }
    }
    if agents.is_empty() {
        agents.push(ParsedAgent {
            slug: normalize_slug(fallback, "imported-bot"),
            title: fallback.to_string(),
            summary: "가져온 번들로 생성된 안전한 읽기 전용 봇".to_string(),
            instructions_md: format!("# {fallback}\n\n안전한 읽기 전용 모드로 동작합니다."),
        });
    }

    let split_previews: Vec<Value> = agents
        .iter()
        .map(|a| json!({ "agentSlug": a.slug, "title": a.title, "summary": a.summary }))
        .collect();
    let chosen = selected_slug
        .and_then(|w| agents.iter().find(|a| a.slug == w))
        .unwrap_or(&agents[0])
        .clone();
    let blockers: Vec<String> = findings
        .iter()
        .filter(|f| f["severity"] == "blocker")
        .map(|f| {
            format!(
                "{}: {}",
                f["code"].as_str().unwrap_or("blocker"),
                f["locator"].as_str().unwrap_or("")
            )
        })
        .collect();
    let has_blockers = !blockers.is_empty();

    let bundle_sha = canonical_bundle_sha256(&files);
    let pack_id = pack_id_override
        .map(str::to_string)
        .unwrap_or_else(|| format!("pack-{}", chosen.slug));
    let pack = json!({
        "packId": pack_id, "packVersion": 1, "title": chosen.title, "summary": chosen.summary,
        "instructionsMd": chosen.instructions_md, "autonomyLevel": 0, "providerBinding": Value::Null,
        "enabledCapabilities": [],
    });
    let pack_str = serde_json::to_string(&pack).unwrap_or_else(|_| "{}".to_string());
    let pack_sha = sha256_lower_hex(pack_str.as_bytes());
    let prev_sha = sha256_lower_hex(format!("{bundle_sha}:{pack_sha}:{format}").as_bytes());
    let loss = json!({ "droppedKeys": dropped, "droppedMultiAgentTopology": agents.len() > 1, "splitAgentPreviews": split_previews });
    let db_in = UpsertInstallIntentInput {
        format: format.to_string(),
        bundle_sha256: bundle_sha.clone(),
        preview_sha256: prev_sha.clone(),
        pack_sha256: Some(pack_sha.clone()),
        pack_json: Some(pack_str),
        loss_report_json: serde_json::to_string(&loss).unwrap_or_else(|_| "{}".to_string()),
        findings_json: serde_json::to_string(&findings).unwrap_or_else(|_| "[]".to_string()),
        has_blockers,
    };
    let (intent, policy_epoch) = run_db(ctx.db, move |db| {
        Ok((
            db.upsert_p45_install_intent(&db_in)?,
            db.current_policy_epoch()?,
        ))
    })
    .await
    .map_err(|err| Box::new(db_error_response(err, b1)))?;

    let wire_files: Vec<Value> = files
        .iter()
        .map(|f| match std::str::from_utf8(&f.bytes) {
            Ok(u) => json!({ "relPath": f.rel_path, "contentUtf8": u }),
            Err(_) => json!({ "relPath": f.rel_path, "contentBase64": encode_b64(&f.bytes) }),
        })
        .collect();
    let preview_json = json!({
        "intentId": intent.intent_id, "format": format, "bundleSha256": bundle_sha,
        "previewSha256": prev_sha, "packSha256": pack_sha, "pack": pack,
        "hasBlockers": has_blockers, "findings": findings, "lossReport": loss,
        "mcpSlotMappings": [], "forced": forced_t1_json(),
    });
    Ok(PersistedPreview {
        policy_epoch,
        preview_json,
        wire_files,
        has_blockers,
        blockers,
        warnings,
        pack_id,
        title: chosen.title,
        summary: chosen.summary,
    })
}

fn import_preview_response(ctx: &Batch3Context<'_>, p: PersistedPreview) -> Response<Full<Bytes>> {
    let status = if p.has_blockers {
        StatusCode::UNPROCESSABLE_ENTITY
    } else {
        StatusCode::OK
    };
    let code = if p.has_blockers {
        json!("security_blockers_detected")
    } else {
        Value::Null
    };
    let msg = if p.has_blockers {
        json!("보안 차단 항목이 감지되어 설치할 수 없습니다.")
    } else {
        Value::Null
    };
    let body = json!({
        "ok": !p.has_blockers,
        "code": code,
        "messageKo": msg,
        "blockers": p.blockers,
        "result": {
            "ok": !p.has_blockers,
            "intentId": p.preview_json["intentId"],
            "packId": p.pack_id,
            "packVersion": 1,
            "bundleSha256": p.preview_json["bundleSha256"],
            "previewSha256": p.preview_json["previewSha256"],
            "policyEpoch": p.policy_epoch,
            "titleKo": p.title,
            "summaryKo": p.summary,
            "warnings": p.warnings,
        },
        "titleKo": p.title,
        "summaryKo": p.summary,
        "policyEpoch": p.policy_epoch,
        "preview": p.preview_json,
        "installPreview": p.preview_json,
        "files": p.wire_files,
    });
    ok_no_store(ctx, status, &body)
}

fn rewrite_github_link(
    raw_url: &str,
) -> Result<(String, bool, String), (StatusCode, &'static str, String)> {
    let parsed = Url::parse(raw_url).map_err(|_| {
        (
            StatusCode::BAD_REQUEST,
            "invalid_url",
            "유효한 URL 형식이 아닙니다.".to_string(),
        )
    })?;
    let host = parsed.host_str().unwrap_or("").to_ascii_lowercase();
    let segs: Vec<&str> = parsed
        .path_segments()
        .map(|s| s.filter(|p| !p.is_empty()).collect())
        .unwrap_or_default();
    let file_name = segs
        .last()
        .copied()
        .filter(|s| !s.is_empty())
        .unwrap_or("BOT.md")
        .to_string();
    let hex40 =
        |s: &str| s.len() == 40 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    if host == "github.com" && segs.len() >= 5 && segs[2] == "blob" {
        let raw_gh = format!(
            "https://raw.githubusercontent.com/{}/{}/{}/{}",
            segs[0],
            segs[1],
            segs[3],
            segs[4..].join("/")
        );
        return Ok((raw_gh, hex40(segs[3]), file_name));
    }
    if host == "raw.githubusercontent.com" && segs.len() >= 4 {
        return Ok((parsed.as_str().to_string(), hex40(segs[2]), file_name));
    }
    Ok((parsed.as_str().to_string(), false, file_name))
}

async fn handle_link_preview(
    ctx: &Batch3Context<'_>,
    b1: &Batch1Context<'_>,
) -> Response<Full<Bytes>> {
    if let Err(resp) = require_local_owner(
        ctx,
        "Remote bot link preview requires a local Desk owner session",
    ) {
        return *resp;
    }
    let body = match ctx.parse_json() {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let Some(raw_url) = jstr(&body, &["url", "link", "sourceUrl"]) else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_url",
            "가져올 링크 URL을 입력해 주세요.",
        );
    };
    let expected_sha = jstr(&body, &["expectedSha256"]).map(str::to_ascii_lowercase);
    if let Some(ref sha) = expected_sha
        && (sha.len() != 64 || !sha.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
    {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_expected_sha256",
            "expectedSha256는 64자리 16진수여야 합니다.",
        );
    }
    let (fetch_url, pinned, file_name) = match rewrite_github_link(raw_url) {
        Ok(v) => v,
        Err((st, code, msg)) => return ctx.err(st, code, &msg),
    };
    if !pinned && expected_sha.is_none() {
        return preview_reject(
            ctx,
            StatusCode::BAD_REQUEST,
            "unpinned_link_requires_sha256",
            "커밋 고정 GitHub URL 또는 expectedSha256 해시가 필요합니다.",
        );
    }
    let resp = match safe_connector_http_request("GET", &fetch_url, &[], None, ctx).await {
        Ok(r) => r,
        Err(fail) => return ctx.err(fail.status, fail.code, &fail.message),
    };
    if (300..400).contains(&resp.status) {
        return preview_reject(
            ctx,
            StatusCode::FORBIDDEN,
            "link_redirect_blocked",
            "리다이렉트되는 외부 링크는 차단됩니다.",
        );
    }
    if !(200..300).contains(&resp.status) {
        return ctx.err(
            StatusCode::BAD_GATEWAY,
            "link_fetch_failed",
            &format!("Remote fetch returned HTTP {}", resp.status),
        );
    }
    if resp.body.is_empty() {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "empty_bundle",
            "Fetched file is empty",
        );
    }
    if resp.body.len() > MAX_BYTES {
        return ctx.err(
            StatusCode::PAYLOAD_TOO_LARGE,
            "link_body_too_large",
            "Fetched remote template exceeds 512 KiB limit",
        );
    }
    let actual_sha = sha256_lower_hex(&resp.body);
    if let Some(ref exp) = expected_sha
        && !ct_eq_hex_64(&actual_sha, exp)
    {
        return preview_reject(
            ctx,
            StatusCode::CONFLICT,
            "sha256_mismatch",
            "SHA-256 해시가 expectedSha256와 일치하지 않습니다.",
        );
    }
    let fmt = ext_format(&file_name);
    let fallback = file_name
        .trim_end_matches(".md")
        .trim_end_matches(".yaml")
        .trim_end_matches(".yml")
        .trim_end_matches(".json");
    let files = vec![BundleFile {
        rel_path: file_name.clone(),
        bytes: resp.body,
    }];
    match analyze_and_persist(
        ctx,
        b1,
        files,
        fmt,
        jstr(&body, &["selectedAgentSlug"]),
        if fallback.is_empty() {
            "링크 봇"
        } else {
            fallback
        },
        None,
    )
    .await
    {
        Ok(p) => import_preview_response(ctx, p),
        Err(r) => *r,
    }
}

async fn handle_template_preview(
    raw_id: &str,
    ctx: &Batch3Context<'_>,
    b1: &Batch1Context<'_>,
) -> Response<Full<Bytes>> {
    let decoded = try_decode_uri_component(raw_id);
    let tid = decoded.trim();
    if tid.is_empty() || tid.contains('/') {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_template_id",
            "Invalid templateId",
        );
    }
    let Some(row) = BUILTIN_TEMPLATES.iter().find(|t| t.0 == tid) else {
        return ctx.err(
            StatusCode::NOT_FOUND,
            "template_not_found",
            &format!("Template '{tid}' not found"),
        );
    };
    let connected = connected_providers(ctx).await;
    let listing = listing_json(row, &connected);
    let bot_md = format!(
        "---\nname: {}\nrole: {}\n---\n# {}\n\n{}\n",
        row.2, row.3, row.2, row.3
    );
    let pack_id = format!("pack-{}", row.0.trim_start_matches("tpl-"));
    let files = vec![BundleFile {
        rel_path: "BOT.md".to_string(),
        bytes: bot_md.into_bytes(),
    }];
    match analyze_and_persist(ctx, b1, files, "bot_md", None, row.2, Some(&pack_id)).await {
        Ok(p) => ok_no_store(
            ctx,
            StatusCode::OK,
            &json!({ "templateId": row.0, "policyEpoch": p.policy_epoch, "listing": listing, "preview": p.preview_json, "files": p.wire_files }),
        ),
        Err(r) => *r,
    }
}

fn is_sensitive_local_path(path: &Path) -> bool {
    let low = path.to_string_lossy().to_ascii_lowercase();
    ".ssh,.gnupg,.aws,.env,id_rsa,id_ed25519,install-token,vault,secrets.json,credentials,keychain"
        .split(',')
        .any(|p| low.contains(p))
}

async fn handle_local_preview(
    ctx: &Batch3Context<'_>,
    b1: &Batch1Context<'_>,
) -> Response<Full<Bytes>> {
    if let Err(resp) = require_local_owner(
        ctx,
        "Local bot import preview requires a local Desk owner session",
    ) {
        return *resp;
    }
    let body = match ctx.parse_json() {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let Some(raw_path) = jstr(&body, &["path", "filePath"])
        .filter(|p| !p.contains('\0'))
        .filter(|p| {
            let p = Path::new(p);
            p.is_absolute() && !p.components().any(|c| matches!(c, Component::ParentDir))
        })
    else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_path",
            "Absolute local path without '..' is required",
        );
    };
    let path = Path::new(raw_path);
    let sensitive_err = || {
        ctx.err(
            StatusCode::FORBIDDEN,
            "forbidden_local_path",
            "Secret or sensitive local paths cannot be imported",
        )
    };
    if is_sensitive_local_path(path) {
        return sensitive_err();
    }
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return ctx.err(
            StatusCode::NOT_FOUND,
            "local_file_not_found",
            "Requested local file does not exist",
        );
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "invalid_local_file_type",
            "Only regular non-symlink local files may be imported",
        );
    }
    let Ok(canon) = std::fs::canonicalize(path) else {
        return ctx.err(
            StatusCode::NOT_FOUND,
            "local_file_not_found",
            "Requested local file does not exist",
        );
    };
    if is_sensitive_local_path(&canon) {
        return sensitive_err();
    }
    let file_name = canon
        .file_name()
        .or_else(|| path.file_name())
        .and_then(|n| n.to_str())
        .unwrap_or("BOT.md")
        .to_string();
    let low = file_name.to_ascii_lowercase();
    if ![".md", ".yaml", ".yml", ".json"]
        .iter()
        .any(|ext| low.ends_with(ext))
    {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "unsupported_local_extension",
            "Local import supports .md, .yaml, .yml, and .json only",
        );
    }
    let mut bytes = Vec::new();
    let read_res = std::fs::File::open(&canon)
        .and_then(|f| f.take(MAX_LOCAL_BYTES + 1).read_to_end(&mut bytes));
    if read_res.is_err() {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "local_file_read_failed",
            "Could not read requested local file",
        );
    }
    if bytes.len() as u64 > MAX_LOCAL_BYTES {
        return ctx.err(
            StatusCode::PAYLOAD_TOO_LARGE,
            "local_file_too_large",
            "Local import file exceeds 256 KiB limit",
        );
    }
    let fmt = ext_format(&file_name);
    let files = vec![BundleFile {
        rel_path: file_name,
        bytes,
    }];
    match analyze_and_persist(
        ctx,
        b1,
        files,
        fmt,
        jstr(&body, &["selectedAgentSlug"]),
        "로컬 봇",
        None,
    )
    .await
    {
        Ok(p) => import_preview_response(ctx, p),
        Err(r) => *r,
    }
}

async fn handle_pack_commit(
    ctx: &Batch3Context<'_>,
    b1: &Batch1Context<'_>,
) -> Response<Full<Bytes>> {
    if let Err(resp) = require_local_owner(
        ctx,
        "Committing bot pack installs requires a local Desk owner session",
    ) {
        return *resp;
    }
    let body = match ctx.parse_json() {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let (files, _) = match parse_files(&body) {
        Ok(v) => v,
        Err((st, code, msg)) => return ctx.err(st, code, &msg),
    };
    let bundle_sha = canonical_bundle_sha256(&files);
    let display_name = jstr(&body, &["displayName"])
        .unwrap_or("가져온 봇")
        .to_string();
    let pack_sha256 = jstr(&body, &["packSha256"])
        .filter(|s| s.len() == 64)
        .map(str::to_ascii_lowercase)
        .unwrap_or_else(|| sha256_lower_hex(format!("pack:{bundle_sha}").as_bytes()));
    let commit_in = CommitPackInstallInput {
        intent_id: jstr(&body, &["intentId"]).unwrap_or("").to_string(),
        preview_sha256: jstr(&body, &["previewSha256"]).unwrap_or("").to_string(),
        approval_id: jstr(&body, &["approvalId"]).unwrap_or("").to_string(),
        policy_epoch: body.get("policyEpoch").and_then(Value::as_i64).unwrap_or(1),
        bundle_sha256: bundle_sha,
        pack_sha256,
        slug: normalize_slug(&display_name, "imported-bot"),
        display_name,
        role: jstr(&body, &["role"])
            .unwrap_or("템플릿에서 생성된 안전한 읽기 전용 봇")
            .to_string(),
        instructions_md: jstr(&body, &["instructionsMd"])
            .unwrap_or("# 가져온 봇\n\n안전한 읽기 전용 모드로 동작합니다.")
            .to_string(),
        origin_template_id: jstr(&body, &["originTemplateId"]).map(str::to_string),
    };
    match run_db(ctx.db, move |db| db.commit_owner_install_pack(&commit_in)).await {
        Ok(v) => ok_no_store(ctx, StatusCode::OK, &v),
        Err(err) => db_error_response(err, b1),
    }
}

fn build_draft(prompt: &str, category: Option<&str>) -> Value {
    let low = prompt.to_ascii_lowercase();
    let (title, tools): (&str, Vec<&str>) = if low.contains("pr")
        || low.contains("리뷰")
        || low.contains("코드")
        || category == Some("coding")
    {
        (
            "코드 리뷰 보조 봇",
            vec!["read_file", "git_diff", "search_code"],
        )
    } else if low.contains("장애")
        || low.contains("로그")
        || low.contains("ops")
        || category == Some("ops")
    {
        ("운영 장애 분석 봇", vec!["read_file", "log_search"])
    } else if low.contains("릴리스") || low.contains("ci") || category == Some("releases_ci") {
        ("릴리스 점검 봇", vec!["read_file", "ci_status"])
    } else if low.contains("문의") || low.contains("고객") || category == Some("support_triage")
    {
        ("고객 문의 분류 봇", vec!["read_ticket", "draft_reply"])
    } else if low.contains("문서") || low.contains("기획") || category == Some("planning_docs")
    {
        ("기획 문서 정리 봇", vec!["read_file", "draft_doc"])
    } else {
        ("맞춤 작업 보조 봇", vec!["read_file", "summarize"])
    };
    let role: String = prompt.chars().take(280).collect();
    let instructions_md = format!(
        "# {title}\n\n## 역할\n{role}\n\n## 안전 원칙\n- 기본 권한은 읽기 전용(T1)으로 유지합니다.\n- 외부 전송·파일 변경 전에는 반드시 소유자 승인을 요청합니다."
    );
    json!({
        "draft": {
            "displayName": title,
            "role": role,
            "instructionsMd": instructions_md,
            "suggestedTriggers": [{ "label": "직접 요청 시 실행 (자동화 꺼짐)", "scheduleMode": "off" }],
            "suggestedTools": tools,
            "suggestedPermission": 0,
        }
    })
}

pub async fn try_handle_bot_templates(
    method: &Method,
    sub: &str,
    ctx: &Batch3Context<'_>,
    b1: &Batch1Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    if *method == Method::GET && (sub == "/templates" || sub == "/role-packs") {
        let q = parse_query_map(ctx.raw_query);
        let cat = q
            .get("category")
            .map(String::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != "all");
        let connected = connected_providers(ctx).await;
        let templates: Vec<Value> = BUILTIN_TEMPLATES
            .iter()
            .filter(|r| cat.is_none_or(|c| r.1 == c))
            .map(|r| listing_json(r, &connected))
            .collect();
        let body = json!({
            "asOf": now_millis(),
            "categories": [
                { "id": "all", "labelKo": "전체" }, { "id": "coding", "labelKo": "개발·코드" },
                { "id": "releases_ci", "labelKo": "릴리스·CI" }, { "id": "support_triage", "labelKo": "지원·분류" },
                { "id": "planning_docs", "labelKo": "기획·문서" }, { "id": "ops", "labelKo": "운영·장애" },
                { "id": "personal_assistant", "labelKo": "개인 비서·채널" }
            ],
            "templates": templates, "rolePacks": templates,
        });
        return Some(json_response_opts(
            StatusCode::OK,
            &body,
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    if *method == Method::POST && sub == "/templates/link/preview" {
        return Some(handle_link_preview(ctx, b1).await);
    }
    if *method == Method::POST
        && let Some(rest) = sub.strip_prefix("/templates/")
        && let Some(raw_id) = rest.strip_suffix("/preview")
    {
        return Some(handle_template_preview(raw_id, ctx, b1).await);
    }
    if *method == Method::POST && (sub == "/import/bundle/preview" || sub == "/packs/preview") {
        let body = match ctx.parse_json() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let (files, fmt) = match parse_files(&body) {
            Ok(v) => v,
            Err((st, code, msg)) => return Some(ctx.err(st, code, &msg)),
        };
        return Some(
            match analyze_and_persist(
                ctx,
                b1,
                files,
                &fmt,
                jstr(&body, &["selectedAgentSlug"]),
                "가져온 봇",
                None,
            )
            .await
            {
                Ok(p) => import_preview_response(ctx, p),
                Err(r) => *r,
            },
        );
    }
    if *method == Method::POST && sub == "/import/local/preview" {
        return Some(handle_local_preview(ctx, b1).await);
    }
    if *method == Method::POST && sub == "/packs/install-approvals" {
        if let Err(resp) = require_local_owner(
            ctx,
            "Creating bot install approvals requires a local Desk owner session",
        ) {
            return Some(*resp);
        }
        let body = match ctx.parse_json() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let intent_id = jstr(&body, &["intentId"]).unwrap_or("").to_string();
        let payload_sha = jstr(&body, &["payloadSha256"]).unwrap_or("").to_string();
        let policy_epoch = body.get("policyEpoch").and_then(Value::as_i64);
        let res = run_db(ctx.db, move |db| {
            let ep = match policy_epoch {
                Some(v) => v,
                None => db.current_policy_epoch()?,
            };
            db.create_owner_install_approval(&intent_id, &payload_sha, Some(ep))
        })
        .await;
        return Some(match res {
            Ok(v) => ok_no_store(ctx, StatusCode::CREATED, &v),
            Err(err) => db_error_response(err, b1),
        });
    }
    if *method == Method::POST
        && let Some(rest) = sub.strip_prefix("/packs/install-approvals/")
        && let Some(raw_aid) = rest.strip_suffix("/approve")
    {
        if let Err(resp) = require_local_owner(
            ctx,
            "Approving bot install approvals requires a local Desk owner session",
        ) {
            return Some(*resp);
        }
        let aid = try_decode_uri_component(raw_aid).trim().to_string();
        let actor = ctx.actor.to_string();
        return Some(
            match run_db(ctx.db, move |db| {
                db.approve_owner_install_approval(&aid, &actor)
            })
            .await
            {
                Ok(v) => ok_no_store(ctx, StatusCode::OK, &v),
                Err(err) => db_error_response(err, b1),
            },
        );
    }
    if *method == Method::POST && sub == "/packs/commit" {
        return Some(handle_pack_commit(ctx, b1).await);
    }
    if *method == Method::POST && sub == "/draft" {
        let body = match ctx.parse_json() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let Some(prompt) = jstr(&body, &["prompt", "description"]) else {
            return Some(ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_draft_prompt",
                "봇 설명(prompt)을 입력해 주세요.",
            ));
        };
        let draft = build_draft(prompt, jstr(&body, &["category"]));
        return Some(json_response_opts(
            StatusCode::OK,
            &draft,
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    None
}
