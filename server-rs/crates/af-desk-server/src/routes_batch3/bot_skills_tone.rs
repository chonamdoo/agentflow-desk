use std::collections::BTreeSet;
use std::path::PathBuf;

use af_desk_db::bot_skills_tone::MAX_TONE_FILE_BYTES;
use af_desk_db::{ImportBotSkillFile, ImportBotSkillInput};
use af_redact::{SecretVerdict, inspect_text_for_persistence};
use af_skill_bundle::skill_md::parse_desk_skill_md;
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use crate::auth::try_decode_uri_component;
use crate::qa_browser::png_diff::{crc32, inflate_raw_deflate};
use crate::qa_browser::policy::decode_base64;
use crate::routes_batch1::{db_error_response, run_db};
use crate::routes_batch3::Batch3Context;
use crate::routes_wave0::json_response_opts;

const MAX_ZIP_DECODED_BYTES: usize = 2 * 1024 * 1024;
const MAX_ZIP_ENTRIES: usize = 128;
const MAX_ZIP_UNCOMPRESSED_BYTES: usize = 4 * 1024 * 1024;
const MAX_SKILL_MD_BYTES: usize = 32_768;
const FORBIDDEN_SKILL_SEGMENTS: &[&str] = &[
    ".git",
    ".agent-flow",
    "agent-flow",
    ".env",
    ".ssh",
    ".aws",
    ".gnupg",
    ".kube",
];

fn decode_b64_compact(raw: &str) -> Option<Vec<u8>> {
    let cleaned: String = raw.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    decode_base64(&cleaned)
}

fn read_u16_le(buf: &[u8], offset: usize) -> Option<u16> {
    let slice = buf.get(offset..offset + 2)?;
    Some(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32_le(buf: &[u8], offset: usize) -> Option<u32> {
    let slice = buf.get(offset..offset + 4)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn api_err(
    ctx: &Batch3Context<'_>,
    status: StatusCode,
    code: &'static str,
    message: impl Into<String>,
) -> Response<Full<Bytes>> {
    let msg = message.into();
    ctx.err(status, code, &msg)
}

fn err_box(
    ctx: &Batch3Context<'_>,
    status: StatusCode,
    code: &'static str,
    message: impl Into<String>,
) -> Box<Response<Full<Bytes>>> {
    Box::new(api_err(ctx, status, code, message))
}

fn bad_zip(ctx: &Batch3Context<'_>, message: &str) -> Box<Response<Full<Bytes>>> {
    err_box(ctx, StatusCode::BAD_REQUEST, "invalid_zip", message)
}

fn normalize_skill_slug(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = true;
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    let trimmed = out.trim_matches('-');
    let truncated: String = trimmed.chars().take(64).collect();
    truncated.trim_matches('-').to_string()
}

fn is_safe_zip_rel_path(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 240
        || trimmed.starts_with(['/', '\\'])
        || trimmed.contains(['\0', '\\', ':'])
    {
        return false;
    }
    for seg in trimmed.split('/') {
        if seg.is_empty()
            || seg == "."
            || seg == ".."
            || seg.bytes().any(|b| b < 0x20 || b == 0x7f)
            || FORBIDDEN_SKILL_SEGMENTS
                .iter()
                .any(|forbidden| seg.eq_ignore_ascii_case(forbidden))
        {
            return false;
        }
    }
    true
}

fn should_skip_zip_noise(raw: &str) -> bool {
    let trimmed = raw.trim();
    trimmed.is_empty()
        || trimmed.ends_with('/')
        || trimmed == ".DS_Store"
        || trimmed.ends_with("/.DS_Store")
        || trimmed.starts_with("__MACOSX/")
}

struct ExtractedZipSkill {
    files: Vec<ImportBotSkillFile>,
    wrapper_slug: Option<String>,
}

fn find_eocd_offset(zip_bytes: &[u8]) -> Option<usize> {
    if zip_bytes.len() < 22 {
        return None;
    }
    let min_pos = zip_bytes.len().saturating_sub(22 + 65_535);
    let mut pos = zip_bytes.len() - 22;
    loop {
        if zip_bytes.get(pos..pos + 4) == Some(b"PK\x05\x06") {
            let comment_len = usize::from(read_u16_le(zip_bytes, pos + 20)?);
            if pos + 22 + comment_len == zip_bytes.len() {
                return Some(pos);
            }
        }
        if pos == min_pos {
            break;
        }
        pos -= 1;
    }
    None
}

fn extract_safe_skill_zip(
    ctx: &Batch3Context<'_>,
    zip_bytes: &[u8],
) -> Result<ExtractedZipSkill, Box<Response<Full<Bytes>>>> {
    if zip_bytes.len() > MAX_ZIP_DECODED_BYTES {
        return Err(err_box(
            ctx,
            StatusCode::PAYLOAD_TOO_LARGE,
            "zip_too_large",
            "Skill ZIP exceeds 2 MiB limit",
        ));
    }
    let Some(eocd_off) = find_eocd_offset(zip_bytes) else {
        return Err(bad_zip(ctx, "Invalid or truncated ZIP archive"));
    };
    let disk_no = read_u16_le(zip_bytes, eocd_off + 4).unwrap_or(0xFFFF);
    let cd_disk = read_u16_le(zip_bytes, eocd_off + 6).unwrap_or(0xFFFF);
    let disk_entries = read_u16_le(zip_bytes, eocd_off + 8).unwrap_or(0xFFFF);
    let total_entries = read_u16_le(zip_bytes, eocd_off + 10).unwrap_or(0xFFFF);
    let cd_size = read_u32_le(zip_bytes, eocd_off + 12).unwrap_or(u32::MAX);
    let cd_offset = read_u32_le(zip_bytes, eocd_off + 16).unwrap_or(u32::MAX);
    if disk_no != 0
        || cd_disk != 0
        || disk_entries != total_entries
        || total_entries == 0xFFFF
        || cd_size == u32::MAX
        || cd_offset == u32::MAX
    {
        return Err(bad_zip(
            ctx,
            "Multi-disk or Zip64 archives are not supported",
        ));
    }
    if usize::from(total_entries) > MAX_ZIP_ENTRIES {
        return Err(err_box(
            ctx,
            StatusCode::UNPROCESSABLE_ENTITY,
            "zip_too_many_files",
            format!("Skill ZIP cannot exceed {MAX_ZIP_ENTRIES} entries"),
        ));
    }

    let cd_start = usize::try_from(cd_offset).unwrap_or(usize::MAX);
    let cd_end = cd_start.saturating_add(usize::try_from(cd_size).unwrap_or(usize::MAX));
    if cd_end > eocd_off {
        return Err(bad_zip(ctx, "Corrupt ZIP central directory offset"));
    }

    let mut cursor = cd_start;
    let mut total_uncompressed = 0usize;
    let mut raw_files = Vec::new();
    let mut seen_paths = BTreeSet::new();

    for _ in 0..total_entries {
        if cursor + 46 > cd_end || zip_bytes.get(cursor..cursor + 4) != Some(b"PK\x01\x02") {
            return Err(bad_zip(ctx, "Corrupt ZIP central directory header"));
        }
        let flags = read_u16_le(zip_bytes, cursor + 8).unwrap_or(0);
        let method = read_u16_le(zip_bytes, cursor + 10).unwrap_or(0xFFFF);
        let expected_crc = read_u32_le(zip_bytes, cursor + 16).unwrap_or(0);
        let comp_size = usize::try_from(read_u32_le(zip_bytes, cursor + 20).unwrap_or(u32::MAX))
            .unwrap_or(usize::MAX);
        let uncomp_size = usize::try_from(read_u32_le(zip_bytes, cursor + 24).unwrap_or(u32::MAX))
            .unwrap_or(usize::MAX);
        let name_len = usize::from(read_u16_le(zip_bytes, cursor + 28).unwrap_or(0));
        let extra_len = usize::from(read_u16_le(zip_bytes, cursor + 30).unwrap_or(0));
        let comment_len = usize::from(read_u16_le(zip_bytes, cursor + 32).unwrap_or(0));
        let ext_attr = read_u32_le(zip_bytes, cursor + 38).unwrap_or(0);
        let local_offset = usize::try_from(read_u32_le(zip_bytes, cursor + 42).unwrap_or(u32::MAX))
            .unwrap_or(usize::MAX);

        let name_start = cursor + 46;
        let name_end = name_start.saturating_add(name_len);
        let next_cursor = name_end
            .saturating_add(extra_len)
            .saturating_add(comment_len);
        if next_cursor > cd_end {
            return Err(bad_zip(ctx, "Truncated ZIP central directory entry"));
        }

        let name_bytes = &zip_bytes[name_start..name_end];
        cursor = next_cursor;

        let Ok(entry_name) = std::str::from_utf8(name_bytes) else {
            return Err(err_box(
                ctx,
                StatusCode::BAD_REQUEST,
                "invalid_zip_path",
                "ZIP entry filename must be UTF-8",
            ));
        };

        let unix_mode = (ext_attr >> 16) & 0o170000;
        if unix_mode == 0o120000 {
            return Err(err_box(
                ctx,
                StatusCode::UNPROCESSABLE_ENTITY,
                "symlink_rejected",
                format!("Symlink entry '{entry_name}' is forbidden in skill ZIP"),
            ));
        }

        if should_skip_zip_noise(entry_name) {
            continue;
        }
        if !is_safe_zip_rel_path(entry_name) {
            return Err(err_box(
                ctx,
                StatusCode::UNPROCESSABLE_ENTITY,
                "zip_slip_blocked",
                format!("Unsafe path '{entry_name}' in skill ZIP"),
            ));
        }
        if (flags & 0x0001) != 0 {
            return Err(err_box(
                ctx,
                StatusCode::BAD_REQUEST,
                "encrypted_zip_unsupported",
                "Encrypted ZIP entries are not supported",
            ));
        }
        if uncomp_size > MAX_ZIP_UNCOMPRESSED_BYTES
            || total_uncompressed.saturating_add(uncomp_size) > MAX_ZIP_UNCOMPRESSED_BYTES
        {
            return Err(err_box(
                ctx,
                StatusCode::UNPROCESSABLE_ENTITY,
                "zip_bomb_blocked",
                "Skill ZIP exceeds 4 MiB uncompressed limit",
            ));
        }

        if local_offset + 30 > cd_start
            || zip_bytes.get(local_offset..local_offset + 4) != Some(b"PK\x03\x04")
        {
            return Err(bad_zip(ctx, "Corrupt ZIP local file header"));
        }
        let local_name_len = usize::from(read_u16_le(zip_bytes, local_offset + 26).unwrap_or(0));
        let local_extra_len = usize::from(read_u16_le(zip_bytes, local_offset + 28).unwrap_or(0));
        let data_start = local_offset
            .saturating_add(30)
            .saturating_add(local_name_len)
            .saturating_add(local_extra_len);
        let data_end = data_start.saturating_add(comp_size);
        if data_end > cd_start {
            return Err(bad_zip(ctx, "Truncated ZIP entry payload"));
        }
        let comp_slice = &zip_bytes[data_start..data_end];
        let remaining_budget = MAX_ZIP_UNCOMPRESSED_BYTES.saturating_sub(total_uncompressed);

        let decompressed = match method {
            0 => {
                if comp_size != uncomp_size {
                    return Err(bad_zip(ctx, "Stored ZIP size mismatch"));
                }
                comp_slice.to_vec()
            }
            8 => inflate_raw_deflate(comp_slice, remaining_budget).map_err(|err| {
                let is_limit = err.message.contains("exceeds");
                err_box(
                    ctx,
                    if is_limit {
                        StatusCode::UNPROCESSABLE_ENTITY
                    } else {
                        StatusCode::BAD_REQUEST
                    },
                    if is_limit {
                        "zip_bomb_blocked"
                    } else {
                        "invalid_zip"
                    },
                    format!("Failed to inflate '{entry_name}': {}", err.message),
                )
            })?,
            other => {
                return Err(err_box(
                    ctx,
                    StatusCode::BAD_REQUEST,
                    "unsupported_zip_compression",
                    format!("Unsupported ZIP compression method {other} for '{entry_name}'"),
                ));
            }
        };

        if decompressed.len() != uncomp_size {
            return Err(err_box(
                ctx,
                StatusCode::UNPROCESSABLE_ENTITY,
                "zip_bomb_blocked",
                format!("Uncompressed size mismatch for '{entry_name}'"),
            ));
        }
        if crc32(&decompressed) != expected_crc {
            return Err(err_box(
                ctx,
                StatusCode::BAD_REQUEST,
                "corrupt_zip",
                format!("CRC-32 mismatch for '{entry_name}'"),
            ));
        }
        total_uncompressed = total_uncompressed.saturating_add(decompressed.len());

        let lower = entry_name.to_ascii_lowercase();
        if !seen_paths.insert(lower) {
            return Err(err_box(
                ctx,
                StatusCode::BAD_REQUEST,
                "duplicate_zip_entry",
                format!("Duplicate entry '{entry_name}' in skill ZIP"),
            ));
        }
        raw_files.push(ImportBotSkillFile {
            rel_path: entry_name.to_string(),
            bytes: decompressed,
        });
    }

    if raw_files.is_empty() {
        return Err(err_box(
            ctx,
            StatusCode::BAD_REQUEST,
            "empty_zip",
            "Skill ZIP contains no files",
        ));
    }

    let has_root_skill_md = raw_files.iter().any(|f| f.rel_path == "SKILL.md");
    if has_root_skill_md {
        return Ok(ExtractedZipSkill {
            files: raw_files,
            wrapper_slug: None,
        });
    }

    let first_prefix = raw_files[0].rel_path.split('/').next().unwrap_or("");
    let all_share_prefix = !first_prefix.is_empty()
        && raw_files
            .iter()
            .all(|f| f.rel_path.starts_with(&format!("{first_prefix}/")));
    if all_share_prefix {
        let stripped_prefix = format!("{first_prefix}/");
        let has_nested_skill_md = raw_files
            .iter()
            .any(|f| f.rel_path == format!("{stripped_prefix}SKILL.md"));
        if has_nested_skill_md {
            let wrapper_slug = normalize_skill_slug(first_prefix);
            let stripped = raw_files
                .into_iter()
                .map(|f| ImportBotSkillFile {
                    rel_path: f
                        .rel_path
                        .strip_prefix(&stripped_prefix)
                        .unwrap_or(&f.rel_path)
                        .to_string(),
                    bytes: f.bytes,
                })
                .collect();
            return Ok(ExtractedZipSkill {
                files: stripped,
                wrapper_slug: (!wrapper_slug.is_empty()).then_some(wrapper_slug),
            });
        }
    }

    Err(err_box(
        ctx,
        StatusCode::BAD_REQUEST,
        "missing_skill_md",
        "Skill ZIP must contain SKILL.md",
    ))
}

struct ParsedSkillMeta {
    name: String,
    description: String,
    triggers: Vec<String>,
    allowed_tools: Vec<String>,
    version: Option<String>,
    instructions_bytes: i64,
}

fn extract_skill_metadata(
    ctx: &Batch3Context<'_>,
    skill_md_bytes: &[u8],
    fallback_slug: &str,
) -> Result<ParsedSkillMeta, Box<Response<Full<Bytes>>>> {
    if skill_md_bytes.len() > MAX_SKILL_MD_BYTES
        || skill_md_bytes.starts_with(&[0xef, 0xbb, 0xbf])
        || skill_md_bytes.contains(&0)
    {
        return Err(err_box(
            ctx,
            StatusCode::BAD_REQUEST,
            "invalid_skill_markdown",
            "SKILL.md must be plain UTF-8 within 32 KiB without BOM or NUL bytes",
        ));
    }
    let Ok(text) = std::str::from_utf8(skill_md_bytes) else {
        return Err(err_box(
            ctx,
            StatusCode::BAD_REQUEST,
            "invalid_skill_markdown",
            "SKILL.md must be valid UTF-8",
        ));
    };
    if text.trim().is_empty() {
        return Err(err_box(
            ctx,
            StatusCode::BAD_REQUEST,
            "invalid_skill_markdown",
            "SKILL.md must not be empty",
        ));
    }
    if let SecretVerdict::Sensitive { reason } | SecretVerdict::Indeterminate { reason } =
        inspect_text_for_persistence(text)
    {
        return Err(err_box(
            ctx,
            StatusCode::UNPROCESSABLE_ENTITY,
            "secret_detected",
            format!("SKILL.md rejected: {reason}"),
        ));
    }

    if let Ok(parsed) = parse_desk_skill_md(skill_md_bytes) {
        return Ok(ParsedSkillMeta {
            name: parsed.name,
            description: parsed.description,
            triggers: Vec::new(),
            allowed_tools: Vec::new(),
            version: (!parsed.version.trim().is_empty()).then_some(parsed.version),
            instructions_bytes: i64::try_from(parsed.body_bytes.max(1)).unwrap_or(1),
        });
    }

    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let (mut name, mut description, mut version) = (String::new(), String::new(), None);
    let body = if let Some((fm, tail)) = normalized.strip_prefix("---\n").and_then(|r| {
        let (fm, after) = r.split_once("\n---")?;
        let ws = after.trim_start_matches([' ', '\t']);
        let tail = ws
            .strip_prefix('\n')
            .or_else(|| ws.is_empty().then_some(""))?;
        Some((fm, tail))
    }) {
        for line in fm
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
        {
            if let Some((k, v)) = line.split_once(':') {
                let t = v.trim();
                let val = if t.len() >= 2
                    && ((t.starts_with('"') && t.ends_with('"'))
                        || (t.starts_with('\'') && t.ends_with('\'')))
                {
                    t[1..t.len() - 1].trim()
                } else {
                    t
                };
                if !val.is_empty() {
                    match k.trim().to_ascii_lowercase().as_str() {
                        "name" if name.is_empty() => name = val.to_string(),
                        "description" if description.is_empty() => {
                            description = val.chars().take(500).collect()
                        }
                        "version" if version.is_none() => version = Some(val.to_string()),
                        _ => {}
                    }
                }
            }
        }
        tail
    } else {
        normalized.as_str()
    };
    for trimmed in body.lines().map(str::trim) {
        if name.is_empty()
            && let Some(h) = trimmed.strip_prefix("# ")
        {
            name = h.trim().to_string();
        } else if description.is_empty() && !trimmed.is_empty() && !trimmed.starts_with('#') {
            description = trimmed.chars().take(500).collect();
        }
        if !name.is_empty() && !description.is_empty() {
            break;
        }
    }
    if name.is_empty() {
        name = fallback_slug.to_string();
    }
    let body_bytes = body.trim().len().clamp(1, MAX_SKILL_MD_BYTES);
    Ok(ParsedSkillMeta {
        name,
        description,
        triggers: Vec::new(),
        allowed_tools: Vec::new(),
        version,
        instructions_bytes: i64::try_from(body_bytes).unwrap_or(1),
    })
}

fn scan_bundle_texts_clean(
    ctx: &Batch3Context<'_>,
    files: &[ImportBotSkillFile],
) -> Result<(), Box<Response<Full<Bytes>>>> {
    for file in files {
        if let Ok(text) = std::str::from_utf8(&file.bytes)
            && let SecretVerdict::Sensitive { reason } | SecretVerdict::Indeterminate { reason } =
                inspect_text_for_persistence(text)
        {
            return Err(err_box(
                ctx,
                StatusCode::UNPROCESSABLE_ENTITY,
                "secret_detected",
                format!("Skill file '{}' rejected: {reason}", file.rel_path),
            ));
        }
    }
    Ok(())
}

fn bots_storage_root(ctx: &Batch3Context<'_>) -> Result<PathBuf, Box<Response<Full<Bytes>>>> {
    let Some(data_dir) = ctx.db.data_dir() else {
        return Err(err_box(
            ctx,
            StatusCode::INTERNAL_SERVER_ERROR,
            "data_dir_unavailable",
            "Desk data directory unavailable",
        ));
    };
    Ok(data_dir.join("bots"))
}

fn require_owner_for_skill_or_tone_mutation(
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    if !crate::oncall_repro::is_owner_approval_actor(ctx.actor) {
        return Some(api_err(
            ctx,
            StatusCode::FORBIDDEN,
            "owner_approval_required",
            "Only a desktop owner or ssh-attach session may modify bot skills or tone files.",
        ));
    }
    None
}

async fn handle_import_skill_zip(bot_id: String, ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    if let Some(resp) = require_owner_for_skill_or_tone_mutation(ctx) {
        return resp;
    }
    let body = match ctx.parse_json() {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let Some(zip_b64) = body
        .get("zipBase64")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return api_err(
            ctx,
            StatusCode::BAD_REQUEST,
            "missing_zip_base64",
            "zipBase64 is required",
        );
    };
    let Some(zip_bytes) = decode_b64_compact(zip_b64) else {
        return api_err(
            ctx,
            StatusCode::BAD_REQUEST,
            "invalid_zip_base64",
            "Invalid base64 payload in zipBase64",
        );
    };
    let extracted = match extract_safe_skill_zip(ctx, &zip_bytes) {
        Ok(v) => v,
        Err(r) => return *r,
    };
    if let Err(r) = scan_bundle_texts_clean(ctx, &extracted.files) {
        return *r;
    }

    let file_stem = body
        .get("fileName")
        .and_then(Value::as_str)
        .map(|s| s.trim().trim_end_matches(".zip").trim_end_matches(".ZIP"))
        .map(normalize_skill_slug)
        .filter(|s| !s.is_empty());
    let fallback_slug = extracted
        .wrapper_slug
        .clone()
        .or_else(|| file_stem.clone())
        .unwrap_or_else(|| "imported-skill".to_string());

    let Some(skill_md_bytes) = extracted
        .files
        .iter()
        .find(|f| f.rel_path == "SKILL.md")
        .map(|f| f.bytes.as_slice())
    else {
        return api_err(
            ctx,
            StatusCode::BAD_REQUEST,
            "missing_skill_md",
            "Skill ZIP must contain SKILL.md",
        );
    };
    let meta = match extract_skill_metadata(ctx, skill_md_bytes, &fallback_slug) {
        Ok(m) => m,
        Err(r) => return *r,
    };

    let explicit_id = body
        .get("skillId")
        .and_then(Value::as_str)
        .map(normalize_skill_slug)
        .filter(|s| !s.is_empty());
    let name_slug = normalize_skill_slug(&meta.name);
    let resolved_skill_id = explicit_id
        .or_else(|| (!name_slug.is_empty()).then_some(name_slug))
        .unwrap_or(fallback_slug);

    let mut triggers = meta.triggers;
    let canonical_trigger = format!("/skill:{resolved_skill_id}");
    if !triggers.iter().any(|t| t == &canonical_trigger) {
        triggers.insert(0, canonical_trigger);
    }

    let bots_root = match bots_storage_root(ctx) {
        Ok(root) => root,
        Err(r) => return *r,
    };
    let b1 = ctx.as_batch1();
    let bid_for_resp = bot_id.clone();
    let res = run_db(ctx.db, move |db| {
        db.install_imported_bot_skill(
            &bot_id,
            &bots_root,
            ImportBotSkillInput {
                skill_id: resolved_skill_id,
                name: meta.name,
                description: meta.description,
                triggers,
                allowed_tools: meta.allowed_tools,
                version: meta.version,
                instructions_bytes: meta.instructions_bytes,
                files: extracted.files,
            },
        )
    })
    .await;

    match res {
        Ok(skill) => json_response_opts(
            StatusCode::CREATED,
            &json!({
                "ok": true,
                "botId": skill.get("botId").and_then(Value::as_str).unwrap_or(&bid_for_resp),
                "skill": skill,
            }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err(err) => db_error_response(err, &b1),
    }
}

async fn handle_unpin_skill(
    bot_id: String,
    raw_skill_id: &str,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    if let Some(resp) = require_owner_for_skill_or_tone_mutation(ctx) {
        return resp;
    }
    let decoded_skill_id = try_decode_uri_component(raw_skill_id);
    let b1 = ctx.as_batch1();
    let res = run_db(ctx.db, move |db| {
        db.unpin_bot_skill(&bot_id, &decoded_skill_id)
    })
    .await;
    match res {
        Ok(payload) => json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp),
        Err(err) => db_error_response(err, &b1),
    }
}

async fn handle_tone_route(
    method: &Method,
    bot_id: String,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    match *method {
        Method::GET => {
            let bid = bot_id.clone();
            let res = run_db(ctx.db, move |db| {
                let bot = db.get_bot(&bid)?;
                let canonical = bot["botId"].as_str().unwrap_or(&bid).to_string();
                let tone = db.get_bot_tone_file(&canonical)?;
                Ok(json!({ "botId": canonical, "tone": tone }))
            })
            .await;
            match res {
                Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            }
        }
        Method::POST | Method::PUT => {
            if let Some(resp) = require_owner_for_skill_or_tone_mutation(ctx) {
                return resp;
            }
            let body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return *r,
            };
            let file_name = body
                .get("fileName")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("tone.md")
                .to_string();
            let content = if let Some(text) = body.get("content").and_then(Value::as_str) {
                text.to_string()
            } else if let Some(b64) = body.get("contentBase64").and_then(Value::as_str) {
                let Some(decoded) = decode_b64_compact(b64) else {
                    return api_err(
                        ctx,
                        StatusCode::BAD_REQUEST,
                        "invalid_tone_file",
                        "Invalid base64 in contentBase64",
                    );
                };
                if decoded.len() > MAX_TONE_FILE_BYTES {
                    return api_err(
                        ctx,
                        StatusCode::PAYLOAD_TOO_LARGE,
                        "tone_file_too_large",
                        "Tone file exceeds 64 KiB limit",
                    );
                }
                match String::from_utf8(decoded) {
                    Ok(s) => s,
                    Err(_) => {
                        return api_err(
                            ctx,
                            StatusCode::BAD_REQUEST,
                            "invalid_tone_file",
                            "Tone file must be valid UTF-8 text",
                        );
                    }
                }
            } else {
                return api_err(
                    ctx,
                    StatusCode::BAD_REQUEST,
                    "empty_tone_file",
                    "content or contentBase64 is required",
                );
            };
            if content.len() > MAX_TONE_FILE_BYTES {
                return api_err(
                    ctx,
                    StatusCode::PAYLOAD_TOO_LARGE,
                    "tone_file_too_large",
                    "Tone file exceeds 64 KiB limit",
                );
            }
            let bid = bot_id.clone();
            let res = run_db(ctx.db, move |db| {
                let bot = db.get_bot(&bid)?;
                let canonical = bot["botId"].as_str().unwrap_or(&bid).to_string();
                let saved = db.set_bot_tone_file(&canonical, &file_name, &content)?;
                Ok(json!({ "ok": true, "botId": canonical, "tone": saved }))
            })
            .await;
            match res {
                Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            }
        }
        Method::DELETE => {
            if let Some(resp) = require_owner_for_skill_or_tone_mutation(ctx) {
                return resp;
            }
            let bid = bot_id.clone();
            let res = run_db(ctx.db, move |db| {
                let bot = db.get_bot(&bid)?;
                let canonical = bot["botId"].as_str().unwrap_or(&bid).to_string();
                let removed = db.delete_bot_tone_file(&canonical)?;
                Ok(json!({ "ok": true, "botId": canonical, "removed": removed }))
            })
            .await;
            match res {
                Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            }
        }
        _ => api_err(
            ctx,
            StatusCode::METHOD_NOT_ALLOWED,
            "method_not_allowed",
            "Method not allowed for /api/bots/:id/tone",
        ),
    }
}

/// Handles `Bot G-4` skill ZIP import/unpin and `Bot G-1` per-bot tone file routes.
pub async fn handle(
    method: &Method,
    trimmed: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let rest = trimmed.strip_prefix("/bots/")?;
    let (raw_bot_id, tail) = rest.split_once('/')?;
    if raw_bot_id.is_empty()
        || matches!(
            raw_bot_id,
            "status"
                | "estop"
                | "create-options"
                | "hosts"
                | "packs"
                | "templates"
                | "import"
                | "draft"
                | "board"
                | "workflows"
                | "library"
                | "approvals"
                | "tickets"
                | "provider-bindings"
                | "health-summary"
                | "hill-climb-runs"
                | "tool-output"
        )
    {
        return None;
    }

    let bot_id = try_decode_uri_component(raw_bot_id);

    if tail == "skills/import" && *method == Method::POST {
        return Some(handle_import_skill_zip(bot_id, ctx).await);
    }

    if let Some(raw_skill_id) = tail.strip_prefix("skills/")
        && !raw_skill_id.is_empty()
        && !raw_skill_id.contains('/')
        && *method == Method::DELETE
    {
        return Some(handle_unpin_skill(bot_id, raw_skill_id, ctx).await);
    }

    if tail == "tone" {
        return Some(handle_tone_route(method, bot_id, ctx).await);
    }

    None
}
