use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Component, Path};
use std::sync::LazyLock;

use af_desk_db::bot_templates::{CommitPackInstallInput, UpsertInstallIntentInput};
use af_desk_db::channel_pairings::ct_eq_hex_64;
use af_desk_db::migrate::DbError;
use af_desk_db::write::{now_millis, sha256_lower_hex, slugify};
use af_redact::encode_base64;
use bytes::Bytes;
use http::header::{CACHE_CONTROL, HeaderValue};
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde::Deserialize;
use serde_json::{Value, json};
use url::Url;

use crate::auth::{IngressMode, try_decode_uri_component};
use crate::batch1_context::{Batch1Context, db_error_response};
use crate::http_primitives::{parse_query_map, run_db};
use crate::qa_browser::policy::decode_base64;
use crate::routes_batch3::Batch3Context;
use crate::routes_batch3::bot_local_import;
use crate::routes_batch3::bots_platform::{
    default_bots_root, default_template_skills, ensure_default_skills_for_bot,
};
use crate::routes_batch3::connectors_runtime::safe_connector_http_request;
use crate::routes_wave0::json_response_opts;

const MAX_BYTES: usize = 524_288;
const MAX_LOCAL_BYTES: u64 = 262_144;
const MAX_FILES: usize = 32;

enum Fail {
    Api(StatusCode, &'static str, String),
    Resp(Box<Response<Full<Bytes>>>),
}

impl From<Box<Response<Full<Bytes>>>> for Fail {
    fn from(r: Box<Response<Full<Bytes>>>) -> Self {
        Self::Resp(r)
    }
}

fn db_fail(err: DbError, b1: &Batch1Context<'_>) -> Fail {
    Fail::Resp(Box::new(db_error_response(err, b1)))
}

fn api(st: StatusCode, code: &'static str, msg: impl Into<String>) -> Fail {
    Fail::Api(st, code, msg.into())
}

fn bad(code: &'static str, msg: impl Into<String>) -> Fail {
    api(StatusCode::BAD_REQUEST, code, msg)
}

fn forb(code: &'static str, msg: impl Into<String>) -> Fail {
    api(StatusCode::FORBIDDEN, code, msg)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TplEntry {
    listing: Value,
    instructions_md: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CatalogData {
    categories: Value,
    templates: Vec<TplEntry>,
    role_packs: Vec<Value>,
    scenario_packs: Vec<Value>,
}

static CATALOG: LazyLock<CatalogData> = LazyLock::new(|| {
    serde_json::from_str(include_str!("bot_templates_catalog.json"))
        .expect("valid bot_templates_catalog.json")
});

#[derive(Clone, Debug)]
pub(crate) struct FirstChatProposalSpec {
    pub(crate) template_id: String,
    pub(crate) routine_id: String,
    pub(crate) title: String,
    pub(crate) prompt_md: String,
    pub(crate) cron: String,
    pub(crate) schedule_mode: &'static str,
    pub(crate) time_of_day: &'static str,
    pub(crate) days_of_week: &'static [&'static str],
    pub(crate) when_ko: String,
}

const WEEKDAY_DAYS: &[&str] = &["mon", "tue", "wed", "thu", "fri"];
const MONDAY_ONLY: &[&str] = &["mon"];

pub(crate) fn first_chat_proposal_for_template(template_id: &str) -> Option<FirstChatProposalSpec> {
    let needle = match template_id.trim() {
        "" => return None,
        "codebase-gardener" => "codebase_gardener",
        other => other,
    };
    let entry = CATALOG.templates.iter().find(|entry| {
        entry
            .listing
            .get("templateId")
            .and_then(Value::as_str)
            .is_some_and(|id| id == needle)
    })?;
    let first_chat_trigger = entry
        .listing
        .get("defaultTriggers")
        .and_then(Value::as_array)
        .and_then(|triggers| {
            triggers.iter().find(|t| {
                t.get("label")
                    .and_then(Value::as_str)
                    .is_some_and(|lbl| lbl == "first_chat")
            })
        })?;
    let title_ko = entry
        .listing
        .get("titleKo")
        .and_then(Value::as_str)
        .unwrap_or(needle);
    let when_ko = first_chat_trigger
        .get("whenKo")
        .and_then(Value::as_str)
        .unwrap_or(title_ko)
        .to_string();
    let (routine_id, cron, days_of_week) = match needle {
        "codebase_gardener" => (
            first_chat_trigger
                .get("routineId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .unwrap_or_else(|| format!("{needle}_follow_up")),
            "0 9 * * 1".to_string(),
            MONDAY_ONLY,
        ),
        _ => (
            format!("{needle}_follow_up"),
            "0 9 * * 1-5".to_string(),
            WEEKDAY_DAYS,
        ),
    };
    Some(FirstChatProposalSpec {
        template_id: needle.to_string(),
        routine_id,
        title: format!("{title_ko} 확인 루틴"),
        prompt_md: entry.instructions_md.clone(),
        cron,
        schedule_mode: "weekly",
        time_of_day: "09:00",
        days_of_week,
        when_ko,
    })
}

pub(crate) fn build_first_chat_proposal_payload(
    origin_template_id: Option<&str>,
    bot_id: &str,
    routines: &[Value],
) -> Option<Value> {
    let spec = origin_template_id.and_then(first_chat_proposal_for_template)?;
    let scoped_id = format!("{bot_id}:{}", spec.routine_id);
    let accepted = routines.iter().any(|r| {
        matches!(
            r.get("routineId").and_then(Value::as_str),
            Some(rid) if rid == scoped_id || rid == spec.routine_id
        )
    });
    Some(json!({
        "templateId": spec.template_id,
        "routineId": spec.routine_id,
        "title": spec.title,
        "promptMd": spec.prompt_md,
        "cron": spec.cron,
        "scheduleMode": spec.schedule_mode,
        "timeOfDay": spec.time_of_day,
        "daysOfWeek": spec.days_of_week,
        "summaryKo": spec.when_ko,
        "accepted": accepted,
    }))
}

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
    routines: Vec<Value>,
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
    let mut r = json_response_opts(status, body, ctx.csp_host, ctx.skip_csp);
    r.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

fn require_local_owner(ctx: &Batch3Context<'_>) -> Result<(), Fail> {
    if matches!(ctx.ingress_mode, IngressMode::Local) && ctx.actor.starts_with("desktop_owner:") {
        Ok(())
    } else {
        Err(forb(
            "local_confirmation_required",
            "Local Nara owner session required",
        ))
    }
}

fn preview_reject(
    ctx: &Batch3Context<'_>,
    st: StatusCode,
    code: &'static str,
    msg: &str,
) -> Response<Full<Bytes>> {
    ok_no_store(
        ctx,
        st,
        &json!({ "ok": false, "code": code, "messageKo": msg, "blockers": [code], "files": [] }),
    )
}

fn decode_b64_ws(input: &str) -> Option<Vec<u8>> {
    let clean: String = input.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    if clean.is_empty() {
        None
    } else {
        decode_base64(&clean)
    }
}

fn normalize_slug(raw: &str, fallback: &str) -> String {
    let s = slugify(raw);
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

fn listing_with_connected(tpl: &TplEntry, connected: &BTreeSet<String>) -> Value {
    let mut v = tpl.listing.clone();
    let (mut needs_setup, mut groups) = (false, BTreeMap::<String, bool>::new());
    if let Some(arr) = v.get_mut("integrations").and_then(Value::as_array_mut) {
        for item in arr {
            let slot = item["slot"].as_str().unwrap_or("").to_ascii_lowercase();
            let ok = connected.contains(&slot);
            if item["requirement"].as_str() == Some("required") && !ok {
                needs_setup = true;
            } else if item["requirement"].as_str() == Some("any_of") {
                let key = item["groupId"].as_str().unwrap_or(&slot).to_string();
                let prev = groups.get(&key).copied().unwrap_or(false);
                groups.insert(key, prev || ok);
            }
            item["state"] = json!(if ok { "connected" } else { "not_connected" });
        }
    }
    v["needsSetup"] = json!(needs_setup || groups.values().any(|s| !*s));
    v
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
        && !t.starts_with(['/', '\\'])
        && !t.contains(['\0', '\\', ':'])
        && !t.split('/').any(|s| s.is_empty() || s == "." || s == "..")
}

fn is_script_path(rel_path: &str) -> bool {
    let low = rel_path.to_ascii_lowercase();
    [
        ".sh", ".bash", ".zsh", ".py", ".js", ".mjs", ".cjs", ".ts", ".ps1", ".bat", ".cmd",
    ]
    .iter()
    .any(|e| low.ends_with(e))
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

pub(super) fn redact_secrets(raw: &str) -> (String, bool) {
    let mut found = false;
    let lines: Vec<&str> = raw
        .lines()
        .map(|line| {
            let low = line.to_ascii_lowercase();
            let hit = (low.contains("-----begin ") && low.contains("private key-----"))
                || line.contains("AFDESK_VAULT_KEY")
                || af_redact::contains_known_plaintext_secret_prefix(line)
                || af_redact::inspect_text_for_persistence(line) != af_redact::SecretVerdict::Clean;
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

pub(super) fn scan_blockers(rel_path: &str, text: &str, findings: &mut Vec<Value>) {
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

pub(super) fn unquote_yaml(raw: &str) -> String {
    let t = raw.trim();
    if t.len() >= 2
        && ((t.starts_with('"') && t.ends_with('"')) || (t.starts_with('\'') && t.ends_with('\'')))
    {
        t[1..t.len() - 1].trim().to_string()
    } else {
        t.to_string()
    }
}

fn push_yaml_agent(
    cur: &mut Option<String>,
    r: &mut String,
    g: &mut String,
    b: &mut String,
    out: &mut Vec<ParsedAgent>,
) {
    let Some(s) = cur.take() else { return };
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
        routines: Vec::new(),
    });
    r.clear();
    g.clear();
    b.clear();
}

fn parse_agents_yaml(raw: &str, dropped: &mut Vec<String>) -> Vec<ParsedAgent> {
    let (mut out, mut cur, mut role, mut goal, mut back, mut in_agents) = (
        Vec::new(),
        None::<String>,
        String::new(),
        String::new(),
        String::new(),
        false,
    );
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
                    push_yaml_agent(&mut cur, &mut role, &mut goal, &mut back, &mut out);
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
                push_yaml_agent(&mut cur, &mut role, &mut goal, &mut back, &mut out);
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
                push_yaml_agent(&mut cur, &mut role, &mut goal, &mut back, &mut out);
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
    push_yaml_agent(&mut cur, &mut role, &mut goal, &mut back, &mut out);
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
        routines: Vec::new(),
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
    let instructions_md = jstr(
        &val,
        &[
            "instructionsMd",
            "systemPrompt",
            "instructions",
            "soulTemplate",
        ],
    )
    .map(str::to_string)
    .unwrap_or_else(|| format!("# {title}\n\n{summary}"));
    let mut routines = Vec::new();
    if let Some(arr) = obj.get("routines").and_then(Value::as_array) {
        let mut forced_pause = false;
        for item in arr.iter().take(32) {
            let Some(robj) = item.as_object() else {
                continue;
            };
            let has_identity = jstr(item, &["routineId", "title", "promptMd"]).is_some();
            if !has_identity {
                continue;
            }
            if robj.get("paused").and_then(Value::as_bool) == Some(false) {
                forced_pause = true;
            }
            let mut normalized = robj.clone();
            let precheck_keys: Vec<String> = normalized
                .keys()
                .filter(|k| k.starts_with("precheck"))
                .cloned()
                .collect();
            for key in precheck_keys {
                normalized.remove(&key);
                let marker = format!("routines[].{key}");
                if !dropped.contains(&marker) {
                    dropped.push(marker);
                }
            }
            normalized.insert("paused".to_string(), json!(true));
            routines.push(Value::Object(normalized));
        }
        if forced_pause {
            dropped.push("routines[].paused".to_string());
        }
    }
    Some(ParsedAgent {
        slug: normalize_slug(&title, "imported-json-bot"),
        title,
        summary,
        instructions_md,
        routines,
    })
}

fn extract_agents(
    files: &[BundleFile],
    fallback: &str,
    dropped: &mut Vec<String>,
) -> Vec<ParsedAgent> {
    let mut agents = Vec::new();
    for f in files {
        let Ok(raw) = std::str::from_utf8(&f.bytes) else {
            continue;
        };
        let (safe, _) = redact_secrets(raw);
        match ext_format(&f.rel_path) {
            "agents_yaml" => {
                let parsed = parse_agents_yaml(&safe, dropped);
                if parsed.is_empty() {
                    agents.push(parse_markdown(&safe, fallback, dropped));
                } else {
                    agents.extend(parsed);
                }
            }
            "json_recipe" => {
                if let Some(p) = parse_json_recipe(&safe, fallback, dropped) {
                    agents.push(p);
                }
            }
            _ if !is_script_path(&f.rel_path) => {
                agents.push(parse_markdown(&safe, fallback, dropped))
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
            routines: Vec::new(),
        });
    }
    agents
}

fn parse_files(body: &Value) -> Result<(Vec<BundleFile>, String), Fail> {
    if let Some(arr) = body.get("files").and_then(Value::as_array)
        && !arr.is_empty()
    {
        if arr.len() > MAX_FILES {
            return Err(api(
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
                decode_b64_ws(b64)
                    .ok_or_else(|| bad("invalid_base64", format!("Invalid base64 for '{rel}'")))?
            } else {
                Vec::new()
            };
            total = total.saturating_add(bytes.len());
            if total > MAX_BYTES {
                return Err(api(
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "bundle_too_large",
                    "Bundle exceeds 512 KiB limit",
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
            return Err(api(
                StatusCode::PAYLOAD_TOO_LARGE,
                "bundle_too_large",
                "rawText exceeds 512 KiB limit",
            ));
        }
        return Ok((
            vec![BundleFile {
                rel_path: file_name.clone(),
                bytes: raw.as_bytes().to_vec(),
            }],
            jstr(body, &["format"])
                .unwrap_or_else(|| ext_format(&file_name))
                .to_string(),
        ));
    }
    if let Some(zip_b64) = jstr(body, &["zipBase64"]) {
        let decoded =
            decode_b64_ws(zip_b64).ok_or_else(|| bad("invalid_zip_base64", "Invalid zipBase64"))?;
        if decoded.len() > MAX_BYTES {
            return Err(api(
                StatusCode::PAYLOAD_TOO_LARGE,
                "bundle_too_large",
                "Decoded bundle exceeds 512 KiB limit",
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
    Err(bad(
        "empty_bundle",
        "At least one bundle file or rawText payload is required",
    ))
}

async fn persist_preview_resp(
    ctx: &Batch3Context<'_>,
    b1: &Batch1Context<'_>,
    files: Vec<BundleFile>,
    spec: (&str, Option<&str>, &str, Option<&str>, bool),
) -> Result<(i64, Value, Vec<Value>, Response<Full<Bytes>>), Fail> {
    let (format, selected_slug, fallback, pack_id_override, wrap_import) = spec;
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
    let agents = extract_agents(&files, fallback, &mut dropped);
    let split_previews: Vec<Value> = agents
        .iter()
        .map(|a| json!({ "agentSlug": a.slug, "title": a.title, "summary": a.summary }))
        .collect();
    let chosen = selected_slug
        .and_then(|w| agents.iter().find(|a| a.slug == w))
        .unwrap_or(&agents[0])
        .clone();
    for routine in chosen.routines.iter().take(32) {
        crate::timezone::validate_routine_timezone_input(routine)
            .map_err(|err| db_fail(err, b1))?;
    }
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
    let mut pack = json!({ "packId": pack_id, "packVersion": 1, "title": chosen.title, "summary": chosen.summary, "instructionsMd": chosen.instructions_md, "skills": [], "routines": chosen.routines, "autonomyLevel": 0, "providerBinding": Value::Null, "enabledCapabilities": [] });
    let pack_sha = sha256_lower_hex(format!("pack:{bundle_sha}").as_bytes());
    let mut preview_key = format!("{bundle_sha}:{pack_sha}:{format}:{}", chosen.slug);
    if let Some(id) = pack_id_override {
        for (skill, version) in default_template_skills(id) {
            preview_key.push_str(&format!(":{id}:{skill}@{version}"));
            pack["originTemplateId"] = json!(id);
        }
    }
    let prev_sha = sha256_lower_hex(preview_key.as_bytes());
    let loss = json!({ "droppedKeys": dropped, "droppedMultiAgentTopology": agents.len() > 1, "splitAgentPreviews": split_previews });
    let db_in = UpsertInstallIntentInput {
        format: format.to_string(),
        bundle_sha256: bundle_sha.clone(),
        preview_sha256: prev_sha.clone(),
        pack_sha256: Some(pack_sha.clone()),
        pack_json: Some(serde_json::to_string(&pack).unwrap_or_else(|_| "{}".to_string())),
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
    .map_err(|e| db_fail(e, b1))?;
    let wire_files: Vec<Value> = files
        .iter()
        .map(|f| match std::str::from_utf8(&f.bytes) {
            Ok(u) => json!({ "relPath": f.rel_path, "contentUtf8": u }),
            Err(_) => json!({ "relPath": f.rel_path, "contentBase64": encode_base64(&f.bytes) }),
        })
        .collect();
    if let Some(fields) = pack.as_object_mut() {
        fields.remove("originTemplateId");
    }
    let preview_json = json!({
        "intentId": intent.intent_id, "format": format, "bundleSha256": bundle_sha, "previewSha256": prev_sha,
        "packSha256": pack_sha, "pack": pack, "hasBlockers": has_blockers, "findings": findings, "lossReport": loss, "mcpSlotMappings": [],
        "forced": { "autonomyLevel": 0, "providerBinding": Value::Null, "enabledCapabilities": [], "routinesPaused": true, "scriptsInert": true },
    });
    let resp = if wrap_import {
        let st = if has_blockers {
            StatusCode::UNPROCESSABLE_ENTITY
        } else {
            StatusCode::OK
        };
        let body = json!({
            "ok": !has_blockers, "code": if has_blockers { json!("security_blockers_detected") } else { Value::Null },
            "messageKo": if has_blockers { json!("보안 차단 항목이 감지되어 설치할 수 없습니다.") } else { Value::Null },
            "blockers": blockers,
            "result": { "ok": !has_blockers, "intentId": intent.intent_id, "packId": pack_id, "packVersion": 1, "bundleSha256": bundle_sha, "previewSha256": prev_sha, "policyEpoch": policy_epoch, "titleKo": chosen.title, "summaryKo": chosen.summary, "warnings": warnings },
            "intentId": intent.intent_id, "format": format, "bundleSha256": bundle_sha, "previewSha256": prev_sha,
            "packSha256": pack_sha, "pack": pack, "findings": findings, "lossReport": loss,
            "titleKo": chosen.title, "summaryKo": chosen.summary, "policyEpoch": policy_epoch,
            "preview": preview_json, "installPreview": preview_json, "files": wire_files,
        });
        ok_no_store(ctx, st, &body)
    } else {
        ok_no_store(ctx, StatusCode::OK, &Value::Null)
    };
    Ok((policy_epoch, preview_json, wire_files, resp))
}

fn rewrite_github_link(raw_url: &str) -> Result<(String, bool, String), Fail> {
    let parsed =
        Url::parse(raw_url).map_err(|_| bad("invalid_url", "유효한 URL 형식이 아닙니다."))?;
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
        return Ok((
            format!(
                "https://raw.githubusercontent.com/{}/{}/{}/{}",
                segs[0],
                segs[1],
                segs[3],
                segs[4..].join("/")
            ),
            hex40(segs[3]),
            file_name,
        ));
    }
    if host == "raw.githubusercontent.com" && segs.len() >= 4 {
        return Ok((parsed.as_str().to_string(), hex40(segs[2]), file_name));
    }
    Ok((parsed.as_str().to_string(), false, file_name))
}

async fn handle_link_preview(
    ctx: &Batch3Context<'_>,
    b1: &Batch1Context<'_>,
) -> Result<Response<Full<Bytes>>, Fail> {
    require_local_owner(ctx)?;
    let body = ctx.parse_json()?;
    let raw_url = jstr(&body, &["url", "link", "sourceUrl"])
        .ok_or_else(|| bad("invalid_url", "가져올 링크 URL을 입력해 주세요."))?;
    let expected_sha = jstr(&body, &["expectedSha256"]).map(str::to_ascii_lowercase);
    if let Some(ref sha) = expected_sha
        && (sha.len() != 64 || !sha.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
    {
        return Err(bad(
            "invalid_expected_sha256",
            "expectedSha256는 64자리 16진수여야 합니다.",
        ));
    }
    let (fetch_url, pinned, file_name) = rewrite_github_link(raw_url)?;
    if !pinned && expected_sha.is_none() {
        return Ok(preview_reject(
            ctx,
            StatusCode::BAD_REQUEST,
            "unpinned_link_requires_sha256",
            "커밋 고정 GitHub URL 또는 expectedSha256 해시가 필요합니다.",
        ));
    }
    let resp = safe_connector_http_request("GET", &fetch_url, &[], None, ctx)
        .await
        .map_err(|f| api(f.status, f.code, f.message))?;
    if (300..400).contains(&resp.status) {
        return Ok(preview_reject(
            ctx,
            StatusCode::FORBIDDEN,
            "link_redirect_blocked",
            "리다이렉트되는 외부 링크는 차단됩니다.",
        ));
    }
    if !(200..300).contains(&resp.status) {
        return Err(api(
            StatusCode::BAD_GATEWAY,
            "link_fetch_failed",
            format!("Remote fetch returned HTTP {}", resp.status),
        ));
    }
    if resp.body.is_empty() {
        return Err(bad("empty_bundle", "Fetched file is empty"));
    }
    if resp.body.len() > MAX_BYTES {
        return Err(api(
            StatusCode::PAYLOAD_TOO_LARGE,
            "link_body_too_large",
            "Fetched remote template exceeds 512 KiB limit",
        ));
    }
    if let Some(ref exp) = expected_sha
        && !ct_eq_hex_64(&sha256_lower_hex(&resp.body), exp)
    {
        return Ok(preview_reject(
            ctx,
            StatusCode::CONFLICT,
            "sha256_mismatch",
            "SHA-256 해시가 expectedSha256와 일치하지 않습니다.",
        ));
    }
    let fmt = ext_format(&file_name);
    let fb = file_name
        .trim_end_matches(".md")
        .trim_end_matches(".yaml")
        .trim_end_matches(".yml")
        .trim_end_matches(".json");
    let files = vec![BundleFile {
        rel_path: file_name.clone(),
        bytes: resp.body,
    }];
    let fb_name = if fb.is_empty() { "링크 봇" } else { fb };
    let slug = jstr(&body, &["selectedAgentSlug"]);
    let (_, _, _, out) =
        persist_preview_resp(ctx, b1, files, (fmt, slug, fb_name, None, true)).await?;
    Ok(out)
}

async fn handle_template_preview(
    raw_id: &str,
    ctx: &Batch3Context<'_>,
    b1: &Batch1Context<'_>,
) -> Result<Response<Full<Bytes>>, Fail> {
    require_local_owner(ctx)?;
    let tid = try_decode_uri_component(raw_id).trim().to_string();
    if tid.is_empty() || tid.contains('/') {
        return Err(bad("invalid_template_id", "Invalid templateId"));
    }
    let tpl = CATALOG
        .templates
        .iter()
        .find(|t| t.listing["templateId"].as_str() == Some(&tid))
        .or_else(|| {
            (tid == "codebase-gardener").then(|| {
                CATALOG
                    .templates
                    .iter()
                    .find(|t| t.listing["templateId"].as_str() == Some("codebase_gardener"))
            })?
        })
        .ok_or_else(|| {
            api(
                StatusCode::NOT_FOUND,
                "template_not_found",
                format!("Template '{tid}' not found"),
            )
        })?;
    let canonical_tid = tpl.listing["templateId"].as_str().unwrap_or(&tid);
    if ctx.body.iter().any(|b| !b.is_ascii_whitespace()) {
        let body = ctx.parse_json()?;
        if let Some(raw_ver) = body.get("packVersion")
            && !raw_ver.is_null()
        {
            let Some(req_ver) = raw_ver.as_i64().filter(|v| *v >= 1) else {
                return Err(bad(
                    "invalid_pack_version",
                    "packVersion must be a positive integer",
                ));
            };
            let current_ver = tpl.listing["packVersion"].as_i64().unwrap_or(1);
            if req_ver != current_ver {
                return Err(api(
                    StatusCode::CONFLICT,
                    "template_changed",
                    format!(
                        "Template '{tid}' packVersion mismatch (requested {req_ver}, current {current_ver})"
                    ),
                ));
            }
        }
    }
    let connected = connected_providers(ctx).await;
    let listing = listing_with_connected(tpl, &connected);
    let (title, summary) = (
        listing["titleKo"].as_str().unwrap_or(&tid),
        listing["summaryKo"].as_str().unwrap_or(""),
    );
    let bot_md = format!(
        "---\nname: {title}\nrole: {summary}\n---\n# {title}\n\n{}\n",
        tpl.instructions_md
    );
    let files = vec![BundleFile {
        rel_path: "BOT.md".to_string(),
        bytes: bot_md.into_bytes(),
    }];
    let spec = ("bot_md", None, title, Some(canonical_tid), false);
    let (ep, prev, wire, _) = persist_preview_resp(ctx, b1, files, spec).await?;
    let mut response = json!({ "templateId": canonical_tid, "policyEpoch": ep, "listing": listing, "preview": prev, "files": wire });
    let skills: Vec<_> = default_template_skills(canonical_tid)
        .iter()
        .map(|(skill, version)| json!({"skillId": skill, "version": version}))
        .collect();
    if let Some(first) = skills.first() {
        response["defaultSkill"] = first.clone();
        response["defaultSkills"] = Value::Array(skills);
    }
    Ok(ok_no_store(ctx, StatusCode::OK, &response))
}

fn is_sensitive_local_path(path: &Path) -> bool {
    let low = path.to_string_lossy().to_ascii_lowercase();
    if [
        "/etc",
        "/etc/",
        "/private/etc",
        "/private/etc/",
        "/var/run",
        "/private/var/run/",
    ]
    .iter()
    .any(|p| low == *p || (p.ends_with('/') && low.starts_with(p)))
    {
        return true;
    }
    ".ssh,.gnupg,.aws,.env,.kube,.docker,.npmrc,.netrc,.git-credentials,id_rsa,id_ed25519,id_dsa,install-token,vault,secrets.json,credentials,keychain".split(',').any(|p| low.contains(p))
}

fn read_safe_local_bundle(raw_path: &str) -> Result<(Vec<BundleFile>, &'static str), Fail> {
    if raw_path.starts_with('~') {
        return Err(forb(
            "forbidden_local_path",
            "Home alias '~' local paths cannot be imported",
        ));
    }
    if raw_path.contains(['\0', '\\'])
        || !Path::new(raw_path).is_absolute()
        || Path::new(raw_path)
            .components()
            .any(|c| matches!(c, Component::ParentDir))
    {
        return Err(bad(
            "invalid_path",
            "Absolute local path without '..' or mixed separators is required",
        ));
    }
    let path = Path::new(raw_path);
    if is_sensitive_local_path(path) {
        return Err(forb(
            "forbidden_local_path",
            "Secret or sensitive local paths cannot be imported",
        ));
    }
    let meta = std::fs::symlink_metadata(path).map_err(|_| {
        api(
            StatusCode::NOT_FOUND,
            "local_file_not_found",
            "Requested local file does not exist",
        )
    })?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(forb(
            "invalid_local_file_type",
            "Only regular non-symlink local files may be imported",
        ));
    }
    let canon = std::fs::canonicalize(path).map_err(|_| {
        api(
            StatusCode::NOT_FOUND,
            "local_file_not_found",
            "Requested local file does not exist",
        )
    })?;
    if is_sensitive_local_path(&canon) {
        return Err(forb(
            "forbidden_local_path",
            "Secret or sensitive local paths cannot be imported",
        ));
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
        return Err(bad(
            "unsupported_local_extension",
            "Local import supports .md, .yaml, .yml, and .json only",
        ));
    }
    let mut bytes = Vec::new();
    std::fs::File::open(&canon)
        .and_then(|f| f.take(MAX_LOCAL_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|_| {
            bad(
                "local_file_read_failed",
                "Could not read requested local file",
            )
        })?;
    if bytes.len() as u64 > MAX_LOCAL_BYTES {
        return Err(api(
            StatusCode::PAYLOAD_TOO_LARGE,
            "local_file_too_large",
            "Local import file exceeds 256 KiB limit",
        ));
    }
    let fmt = ext_format(&file_name);
    Ok((
        vec![BundleFile {
            rel_path: file_name,
            bytes,
        }],
        fmt,
    ))
}

async fn handle_source_preview(
    source_id: &str,
    ctx: &Batch3Context<'_>,
    b1: &Batch1Context<'_>,
) -> Result<Response<Full<Bytes>>, Fail> {
    if source_id != bot_local_import::SOURCE_ID {
        return Err(bad("invalid_source", "지원하지 않는 가져오기 원본입니다."));
    }
    let refused = |code: &str, message: &str, skipped: &[String]| {
        let body =
            json!({ "ok": false, "code": code, "messageKo": message, "skippedPaths": skipped });
        ok_no_store(ctx, StatusCode::UNPROCESSABLE_ENTITY, &body)
    };
    let Some(local) = bot_local_import::read_docs(ctx.db.data_dir().unwrap_or(ctx.data_dir)) else {
        return Ok(refused(
            "source_not_found",
            "가져올 수 있는 원본 폴더가 없습니다.",
            &[],
        ));
    };
    let blocked = |findings: &[Value], skipped: &[String]| {
        let listed: Vec<String> = findings
            .iter()
            .map(|finding| {
                format!(
                    "{}: {}",
                    finding["code"].as_str().unwrap_or("blocker"),
                    finding["locator"].as_str().unwrap_or("")
                )
            })
            .collect();
        let message = format!(
            "보안 차단 항목이 감지되어 설치할 수 없습니다. ({})",
            listed.join(", ")
        );
        refused("security_blockers_detected", &message, skipped)
    };
    let findings = bot_local_import::blockers(&local.docs);
    if !findings.is_empty() {
        return Ok(blocked(&findings, &local.skipped));
    }
    let bundle = bot_local_import::bundle(&local.docs);
    let mut skipped = local.skipped;
    skipped.extend(bundle.unused);
    if bundle.used.is_empty() {
        return Ok(refused(
            "no_importable_metadata",
            "비밀 정보를 빼면 가져올 수 있는 봇 파일이 없습니다.",
            &skipped,
        ));
    }
    let files = vec![BundleFile {
        rel_path: format!("{source_id}-imported.md"),
        bytes: bundle.text.into_bytes(),
    }];
    let spec = ("bot_md", None, "로컬 봇", None, false);
    let (ep, preview, wire_files, _) = persist_preview_resp(ctx, b1, files, spec).await?;
    if preview["hasBlockers"] == true {
        let findings = preview["findings"]
            .as_array()
            .map_or(&[][..], Vec::as_slice);
        return Ok(blocked(findings, &skipped));
    }
    let body = json!({
        "ok": true,
        "sourceId": source_id,
        "intentId": preview["intentId"],
        "bundleSha256": preview["bundleSha256"],
        "previewSha256": preview["previewSha256"],
        "policyEpoch": ep,
        "importedFiles": bundle.used,
        "skippedPaths": skipped,
        "suggestedName": preview["pack"]["title"],
        "suggestedSummary": preview["pack"]["summary"],
        "suggestedInstructionsMd": preview["pack"]["instructionsMd"],
        "files": wire_files,
        "installPreview": preview
    });
    Ok(ok_no_store(ctx, StatusCode::OK, &body))
}

async fn handle_pack_commit(
    ctx: &Batch3Context<'_>,
    b1: &Batch1Context<'_>,
) -> Result<Response<Full<Bytes>>, Fail> {
    require_local_owner(ctx)?;
    let body = ctx.parse_json()?;
    let (files, _) = parse_files(&body)?;
    let bundle_sha = canonical_bundle_sha256(&files);
    let mut dropped = Vec::new();
    let parsed = extract_agents(&files, "가져온 봇", &mut dropped);
    let chosen = jstr(&body, &["selectedAgentSlug"])
        .and_then(|w| parsed.iter().find(|a| a.slug == w))
        .unwrap_or(&parsed[0]);
    let display_name = jstr(&body, &["displayName"])
        .unwrap_or(&chosen.title)
        .to_string();
    let slug = match jstr(&body, &["slug"]) {
        Some(s) => normalize_slug(s, "imported-bot"),
        None => format!(
            "{}-{}",
            normalize_slug(&display_name, "bot")
                .chars()
                .take(40)
                .collect::<String>(),
            &bundle_sha[..6]
        ),
    };
    let pack_sha256 = jstr(&body, &["packSha256"])
        .map(str::to_ascii_lowercase)
        .unwrap_or_else(|| sha256_lower_hex(format!("pack:{bundle_sha}").as_bytes()));
    let commit_in = CommitPackInstallInput {
        intent_id: jstr(&body, &["intentId"]).unwrap_or("").to_string(),
        preview_sha256: jstr(&body, &["previewSha256"]).unwrap_or("").to_string(),
        approval_id: jstr(&body, &["approvalId"]).unwrap_or("").to_string(),
        policy_epoch: body.get("policyEpoch").and_then(Value::as_i64).unwrap_or(1),
        bundle_sha256: bundle_sha,
        pack_sha256,
        slug,
        display_name,
        role: jstr(&body, &["role"])
            .unwrap_or(&chosen.summary)
            .to_string(),
        instructions_md: jstr(&body, &["instructionsMd"])
            .unwrap_or(&chosen.instructions_md)
            .to_string(),
        origin_template_id: jstr(&body, &["originTemplateId"])
            .filter(|id| {
                default_template_skills(id).is_empty()
                    || !CATALOG.templates.iter().any(|tpl| {
                        tpl.listing["templateId"]
                            .as_str()
                            .is_some_and(|tid| tid.replace('_', "-") == id.replace('_', "-"))
                    })
            })
            .map(str::to_string),
    };
    let bots_root = default_bots_root(ctx);
    run_db(ctx.db, move |db| {
        let (result, approved_template) = db.commit_owner_install_pack_checked(
            &commit_in,
            crate::timezone::validate_routine_timezone_input,
        )?;
        if let Some(origin) = approved_template.as_deref()
            && let Some(id) = result["botId"].as_str()
            && let Err(err) = ensure_default_skills_for_bot(db, &bots_root, id, "", Some(origin))
        {
            eprintln!("Default skill auto-equip warning for bot {id}: {err}");
        }
        Ok(result)
    })
    .await
    .map(|v| ok_no_store(ctx, StatusCode::OK, &v))
    .map_err(|e| db_fail(e, b1))
}

const DRAFT_RULES: &[(&[&str], &str, &str, &[&str])] = &[
    (
        &["pr", "리뷰", "코드"],
        "coding",
        "코드 리뷰 보조 봇",
        &["fs.read.inspect", "git_diff"],
    ),
    (
        &["장애", "로그", "ops"],
        "ops",
        "운영 장애 분석 봇",
        &["connector.ops.read", "log_search"],
    ),
    (
        &["릴리스", "ci"],
        "releases_ci",
        "릴리스 점검 봇",
        &["fs.read.inspect", "ci_status"],
    ),
    (
        &["문의", "고객"],
        "support_triage",
        "고객 문의 분류 봇",
        &["read_ticket", "draft_reply"],
    ),
    (
        &["문서", "기획"],
        "planning_docs",
        "기획 문서 정리 봇",
        &["fs.read.inspect", "fs.write.scratch"],
    ),
];

fn build_draft(prompt: &str, category: Option<&str>) -> Value {
    let low = prompt.to_ascii_lowercase();
    let (_, _, title, tools) = DRAFT_RULES
        .iter()
        .copied()
        .find(|(kws, cat, _, _)| category == Some(*cat) || kws.iter().any(|k| low.contains(k)))
        .unwrap_or((
            &[],
            "",
            "맞춤 작업 보조 봇",
            &["fs.read.inspect", "summarize"],
        ));
    let trig = if ["매일", "평일", "매주", "아침", "morning", "weekday"]
        .iter()
        .any(|k| low.contains(k))
    {
        json!({ "label": "예약 초안 (초기 일시정지)", "cron": "0 9 * * 1-5", "scheduleMode": "weekly" })
    } else {
        json!({ "label": "직접 요청 시 실행 (자동화 꺼짐)", "scheduleMode": "off" })
    };
    let role: String = prompt.chars().take(280).collect();
    let instructions_md = format!(
        "# {title}\n\n## 역할\n{role}\n\n## 안전 원칙\n- 기본 권한은 읽기 전용(T1)으로 유지합니다.\n- 외부 전송·파일 변경 전에는 반드시 소유자 승인을 요청합니다."
    );
    json!({ "draft": { "displayName": title, "role": role, "instructionsMd": instructions_md, "suggestedTriggers": [trig], "suggestedTools": tools, "suggestedPermission": 0 } })
}

async fn post_inner(
    sub: &str,
    ctx: &Batch3Context<'_>,
    b1: &Batch1Context<'_>,
) -> Result<Option<Response<Full<Bytes>>>, Fail> {
    let resp = match sub {
        "/templates/link/preview" => handle_link_preview(ctx, b1).await?,
        "/import/bundle/preview" | "/packs/preview" => {
            require_local_owner(ctx)?;
            let body = ctx.parse_json()?;
            let (files, fmt) = parse_files(&body)?;
            let slug = jstr(&body, &["selectedAgentSlug"]);
            persist_preview_resp(ctx, b1, files, (&fmt, slug, "가져온 봇", None, true))
                .await?
                .3
        }
        "/import/local/preview" => {
            require_local_owner(ctx)?;
            let body = ctx.parse_json()?;
            if let Some(source_id) = jstr(&body, &["sourceId"]) {
                return handle_source_preview(source_id, ctx, b1).await.map(Some);
            }
            let raw_path = jstr(&body, &["path", "filePath"]).ok_or_else(|| {
                bad(
                    "invalid_path",
                    "Absolute local path without '..' is required",
                )
            })?;
            let (files, fmt) = read_safe_local_bundle(raw_path)?;
            let slug = jstr(&body, &["selectedAgentSlug"]);
            persist_preview_resp(ctx, b1, files, (fmt, slug, "로컬 봇", None, true))
                .await?
                .3
        }
        "/packs/install-approvals" => {
            require_local_owner(ctx)?;
            let body = ctx.parse_json()?;
            let (iid, psha, ep) = (
                jstr(&body, &["intentId"]).unwrap_or("").to_string(),
                jstr(&body, &["payloadSha256"]).unwrap_or("").to_string(),
                body.get("policyEpoch").and_then(Value::as_i64),
            );
            let v = run_db(ctx.db, move |db| {
                let epoch = match ep {
                    Some(v) => v,
                    None => db.current_policy_epoch()?,
                };
                db.create_owner_install_approval(&iid, &psha, Some(epoch))
            })
            .await
            .map_err(|e| db_fail(e, b1))?;
            ok_no_store(ctx, StatusCode::CREATED, &v)
        }
        "/packs/commit" => handle_pack_commit(ctx, b1).await?,
        "/draft" => {
            let body = ctx.parse_json()?;
            let prompt = jstr(&body, &["text", "prompt", "description"])
                .ok_or_else(|| bad("invalid_draft_prompt", "봇 설명(prompt)을 입력해 주세요."))?;
            json_response_opts(
                StatusCode::OK,
                &build_draft(prompt, jstr(&body, &["category"])),
                ctx.csp_host,
                ctx.skip_csp,
            )
        }
        _ if sub.starts_with("/templates/") && sub.ends_with("/preview") => {
            handle_template_preview(
                &sub["/templates/".len()..sub.len() - "/preview".len()],
                ctx,
                b1,
            )
            .await?
        }
        _ if sub.starts_with("/packs/install-approvals/") && sub.ends_with("/approve") => {
            require_local_owner(ctx)?;
            let raw_aid = &sub["/packs/install-approvals/".len()..sub.len() - "/approve".len()];
            let (aid, actor) = (
                try_decode_uri_component(raw_aid).trim().to_string(),
                ctx.actor.to_string(),
            );
            let v = run_db(ctx.db, move |db| {
                db.approve_owner_install_approval(&aid, &actor)
            })
            .await
            .map_err(|e| db_fail(e, b1))?;
            ok_no_store(ctx, StatusCode::OK, &v)
        }
        _ => return Ok(None),
    };
    Ok(Some(resp))
}

pub async fn try_handle_bot_templates(
    method: &Method,
    sub: &str,
    ctx: &Batch3Context<'_>,
    b1: &Batch1Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    if *method == Method::GET && sub == "/packs" {
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "packs": CATALOG.scenario_packs }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    if *method == Method::GET && (sub == "/templates" || sub == "/role-packs") {
        let q = parse_query_map(ctx.raw_query);
        let cat = q
            .get("category")
            .map(String::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != "all");
        let connected = connected_providers(ctx).await;
        let templates: Vec<Value> = CATALOG
            .templates
            .iter()
            .filter(|r| cat.is_none_or(|c| r.listing["galleryCategory"].as_str() == Some(c)))
            .map(|r| listing_with_connected(r, &connected))
            .collect();
        let role_packs: Vec<Value> = CATALOG
            .role_packs
            .iter()
            .filter(|p| cat.is_none_or(|c| p["category"].as_str() == Some(c)))
            .cloned()
            .collect();
        let body = json!({ "asOf": now_millis(), "categories": CATALOG.categories, "templates": templates, "packs": role_packs, "rolePacks": role_packs });
        return Some(json_response_opts(
            StatusCode::OK,
            &body,
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    if *method == Method::POST {
        return match post_inner(sub, ctx, b1).await {
            Ok(opt) => opt,
            Err(Fail::Api(s, c, m)) => Some(ctx.err(s, c, &m)),
            Err(Fail::Resp(resp)) => Some(*resp),
        };
    }
    None
}
