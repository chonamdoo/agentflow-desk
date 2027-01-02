use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex as StdMutex, OnceLock};

use af_desk_db::bot_answer_source::BindingWriteMode;
use af_desk_db::bot_policy::{
    ActionAmount, ActionClass, ActionTarget, DecisionEffect, TargetKind, ToolRoute,
};
use af_desk_db::bot_skill_health::{
    DEFAULT_HEALTH_WINDOW_DAYS, MAX_HEALTH_WINDOW_DAYS, MIN_HEALTH_WINDOW_DAYS,
};
use af_desk_db::history_paging::{parse_decimal_cursor, parse_history_page_limit};
use af_desk_db::rooms::attach_room_workspace_fields;
use af_desk_db::write::{new_uuid, now_millis, sha256_lower_hex};
use af_desk_db::write_bots::{
    AppendMemoryNoteInput, ApproveMemoryProposalInput, ConsumeBotApprovalInput, PinBotSkillInput,
    ProposeBotToolInput, ProposeMemoryNoteInput, RecordToolReceiptInput, UpdateMemoryNotePatch,
    compute_bot_page_hashes_from_stored_bundle, legacy_bot_page_metadata_sha256,
    validate_stored_bot_page_bundle_for_legacy_upgrade,
};
use af_redact::{
    SecretVerdict, inspect_chat_markdown_for_persistence, redact_sensitive_text_untruncated,
    redacted_marker,
};
use af_skills_mcp::overlap::compare_semver;
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde::Deserialize;
use serde_json::{Map, Value, json};

pub use crate::agy_routing::ALLOWED_ACTION_KINDS;
use crate::artifact_security::with_sandboxed_artifact_headers;
use crate::chat_attachments::{
    format_attachments_prompt_block, format_attachments_summary, prepare_room_uploads,
};

use crate::batch1_context::db_error_response;
use crate::bot_chat_runner::{
    BotChatRuntime, apply_direct_turn_options, prepare_direct_chat_turn, spawn_bot_chat_turn,
};
use crate::event_hub::sync_db_events_and_notify;
use crate::features::af_cli::delegation::{
    AfDelegationApprovalBinding, AfDelegationOutcome, AfDelegationParams, DelegationOrigin,
    abort_af_delegation_best_effort, check_project_allows_code_delegation,
    extract_delegation_target_paths, start_af_delegation,
};
use crate::features::read_api::registry::Registry;
use crate::http_primitives::{parse_query_map, resolve_contained_path, run_db};
use crate::room_runner::{
    RoomReplyTarget, RoomRunRequest, RoomRunnerRuntime, cancel_active_room_run,
    halt_active_room_run, has_active_room_run, spawn_room_run,
};
use crate::routes_batch3::Batch3Context;
use crate::routes_batch3::bot_binding::{handle_binding_switch, handle_installed_binding_write};
use crate::routes_batch3::bot_local_import;
use crate::routes_batch3::qa_summary_turn::{gate_unbound_proposed_action, parse_proposed_action};
use crate::routes_batch3::skill_script_approvals;
use crate::routes_wave0::{json_error_opts, json_response_opts};

const FORBIDDEN_SKILL_PATH_SEGMENTS: &[&str] = &[".git", ".agent-flow", "agent-flow"];
const DEEP_RESEARCH_SKILL_ID: &str = "deep-research";
const DEEP_RESEARCH_SKILL_VERSION: &str = "1.0.0";
const MULTI_PLATFORM_UI_DESIGN_SKILL_ID: &str = "multi-platform-ui-design";
const MULTI_PLATFORM_UI_DESIGN_SKILL_VERSION: &str = "1.0.2";
const CODEBASE_GARDENER_SKILL_ID: &str = "codebase-gardener";
const CODEBASE_GARDENER_SKILL_VERSION: &str = "3.0.0";
const WRITING_EDITOR_SKILL_ID: &str = "write-for-work";
const WRITING_EDITOR_SKILL_VERSION: &str = "1.0.0";

pub fn is_market_research_bot(slug: &str, origin_template_id: Option<&str>) -> bool {
    let template_match = origin_template_id
        .map(str::trim)
        .is_some_and(|tpl| tpl == "market-research" || tpl == "market_research");
    let normalized_slug = slug.trim();
    template_match
        || normalized_slug == "market-research"
        || normalized_slug.starts_with("market-research-")
}

pub fn is_ui_design_bot(slug: &str, origin_template_id: Option<&str>) -> bool {
    let template_match = origin_template_id.map(str::trim).is_some_and(|tpl| {
        matches!(
            tpl,
            "ui-design" | "ui_design" | "ui-design-bot" | "multi-platform-ui-design"
        )
    });
    let normalized_slug = slug.trim();
    template_match || normalized_slug == "ui-design" || normalized_slug.starts_with("ui-design-")
}

pub use crate::providers::improvement_scope::is_codebase_gardener_bot;

fn is_writing_editor_bot(slug: &str, origin_template_id: Option<&str>) -> bool {
    match origin_template_id
        .map(str::trim)
        .filter(|id| !id.is_empty())
    {
        Some(id) => matches!(id, "writing-editor" | "writing_editor"),
        None => {
            let slug = slug.trim();
            slug == "writing-editor"
                || slug.strip_prefix("writing-editor-").is_some_and(|suffix| {
                    !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit())
                })
        }
    }
}

type SkillSpec = (&'static str, &'static str);

pub(super) fn default_template_skills(id: &str) -> &'static [SkillSpec] {
    default_skills_for_bot("", Some(id))
}

fn default_skills_for_bot(slug: &str, origin_template_id: Option<&str>) -> &'static [SkillSpec] {
    if is_writing_editor_bot(slug, origin_template_id) {
        &[
            (WRITING_EDITOR_SKILL_ID, WRITING_EDITOR_SKILL_VERSION),
            ("edit-manuscript", "1.0.0"),
        ]
    } else if is_market_research_bot(slug, origin_template_id) {
        &[(DEEP_RESEARCH_SKILL_ID, DEEP_RESEARCH_SKILL_VERSION)]
    } else if is_ui_design_bot(slug, origin_template_id) {
        &[(
            MULTI_PLATFORM_UI_DESIGN_SKILL_ID,
            MULTI_PLATFORM_UI_DESIGN_SKILL_VERSION,
        )]
    } else if is_codebase_gardener_bot(slug, origin_template_id) {
        &[(CODEBASE_GARDENER_SKILL_ID, CODEBASE_GARDENER_SKILL_VERSION)]
    } else {
        &[]
    }
}

pub fn ensure_default_skills_for_bot(
    db: &af_desk_db::DeskDb,
    bots_root: &Path,
    bot_id: &str,
    slug: &str,
    origin_template_id: Option<&str>,
) -> Result<bool, String> {
    let mut installed = false;
    for &(skill_id, skill_version) in default_skills_for_bot(slug, origin_template_id) {
        installed |= ensure_default_skill(db, bots_root, bot_id, skill_id, skill_version)?;
    }
    Ok(installed)
}

fn ensure_default_skill(
    db: &af_desk_db::DeskDb,
    bots_root: &Path,
    bot_id: &str,
    skill_id: &str,
    skill_version: &str,
) -> Result<bool, String> {
    let releases = af_skill_bundle::registry::reviewed_releases().map_err(|e| e.to_string())?;
    let existing = db.list_bot_skills(bot_id).map_err(|e| e.to_string())?;
    let installed_tree = existing
        .iter()
        .find(|skill| skill.get("skillId").and_then(Value::as_str) == Some(skill_id))
        .map(|skill| {
            skill
                .get("treeSha256")
                .and_then(Value::as_str)
                .unwrap_or_default()
        });
    let release = match installed_tree {
        None => {
            let Some(release) = releases
                .iter()
                .find(|r| r.id == skill_id && r.release.version == skill_version)
            else {
                return Ok(false);
            };
            if release.release.revoked {
                return Ok(false);
            }
            release
        }
        Some(tree) => {
            let on_revoked = releases
                .iter()
                .any(|r| r.id == skill_id && r.release.revoked && r.release.tree.sha256 == tree);
            if !on_revoked {
                return Ok(false);
            }
            let Some(release) = releases
                .iter()
                .filter(|r| r.id == skill_id && !r.release.revoked)
                .max_by(|a, b| compare_stable_first(&a.release.version, &b.release.version))
            else {
                return Ok(false);
            };
            release
        }
    };
    db.install_bot_skill_release(
        bot_id,
        bots_root,
        skill_id,
        &release.release.version,
        &release.release.tree.sha256,
    )
    .map_err(|e| e.to_string())?;
    Ok(true)
}

pub fn compare_stable_first(left: &str, right: &str) -> std::cmp::Ordering {
    let is_stable = |v: &str| !v.split('+').next().unwrap_or(v).contains('-');
    is_stable(left)
        .cmp(&is_stable(right))
        .then_with(|| compare_semver(left, right))
}

pub fn migrate_purged_skills_for_bot(
    db: &af_desk_db::DeskDb,
    bots_root: &Path,
    bot_id: &str,
) -> Result<usize, String> {
    let releases = af_skill_bundle::registry::reviewed_releases().map_err(|e| e.to_string())?;
    let existing = db.list_bot_skills(bot_id).map_err(|e| e.to_string())?;
    let mut migrated = 0usize;
    for skill in &existing {
        let Some(skill_id) = skill.get("skillId").and_then(Value::as_str) else {
            continue;
        };
        let Some(tree) = skill.get("treeSha256").and_then(Value::as_str) else {
            continue;
        };
        let on_purged = releases.iter().any(|r| {
            r.id == skill_id
                && r.release.revoked
                && r.release.purged
                && r.release.tree.sha256 == tree
        });
        if !on_purged {
            continue;
        }
        let Some(successor) = releases
            .iter()
            .filter(|r| r.id == skill_id && !r.release.revoked && !r.release.purged)
            .max_by(|a, b| compare_stable_first(&a.release.version, &b.release.version))
        else {
            continue;
        };
        db.install_bot_skill_release(
            bot_id,
            bots_root,
            skill_id,
            &successor.release.version,
            &successor.release.tree.sha256,
        )
        .map_err(|e| e.to_string())?;
        migrated += 1;
    }
    Ok(migrated)
}

pub fn backfill_default_bot_skills_on_boot(
    db: &af_desk_db::DeskDb,
    data_dir: &Path,
) -> Result<usize, String> {
    let (estop_active, _) = db.get_estop().map_err(|e| e.to_string())?;
    if estop_active {
        return Ok(0);
    }
    let bots = db.list_bots().map_err(|e| e.to_string())?;
    let canon_root = fs::canonicalize(data_dir).unwrap_or_else(|_| data_dir.to_path_buf());
    let bots_root = canon_root.join("bots");
    let mut equipped = 0usize;
    for bot in &bots {
        let state = bot.get("state").and_then(Value::as_str).unwrap_or("active");
        if state.eq_ignore_ascii_case("archived") {
            continue;
        }
        let Some(bot_id) = bot.get("botId").and_then(Value::as_str) else {
            continue;
        };
        let slug = bot.get("slug").and_then(Value::as_str).unwrap_or("");
        let origin_template_id = bot.get("originTemplateId").and_then(Value::as_str);
        match ensure_default_skills_for_bot(db, &bots_root, bot_id, slug, origin_template_id) {
            Ok(true) => equipped += 1,
            Ok(false) => {}
            Err(err) => {
                eprintln!("Default bot skill backfill warning for bot {bot_id}: {err}");
            }
        }
        match migrate_purged_skills_for_bot(db, &bots_root, bot_id) {
            Ok(count) => equipped += count,
            Err(err) => {
                eprintln!("Purged bot skill backfill warning for bot {bot_id}: {err}");
            }
        }
    }
    Ok(equipped)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct EvaluateToolTargetDto {
    kind: TargetKind,
    value: String,
    #[serde(default)]
    url_sha256: Option<String>,
    #[serde(default)]
    element_sha256: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct EvaluateToolAmountDto {
    currency: String,
    minor: u64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct EvaluateToolRequestDto {
    #[serde(default)]
    tool: Option<String>,
    #[serde(default)]
    tool_name: Option<String>,
    #[serde(default)]
    turn_key: Option<String>,
    #[serde(default)]
    slot: Option<i64>,
    #[serde(default)]
    action_class: Option<ActionClass>,
    #[serde(default)]
    reversible: Option<bool>,
    #[serde(default)]
    route: Option<ToolRoute>,
    #[serde(default)]
    target: Option<EvaluateToolTargetDto>,
    #[serde(default)]
    args: Option<Value>,
    #[serde(default)]
    input_schema: Option<Value>,
    #[serde(default)]
    schema_sha256: Option<String>,
    #[serde(default)]
    tool_manifest_sha256: Option<String>,
    #[serde(default)]
    credential_id: Option<String>,
    #[serde(default)]
    amount: Option<EvaluateToolAmountDto>,
    #[serde(default)]
    tainted: Option<bool>,
    #[serde(default)]
    in_room_handoff: Option<bool>,
    #[serde(default)]
    run_id: Option<String>,
    #[serde(default)]
    step_id: Option<String>,
    #[serde(default)]
    channel: Option<String>,
}

struct ParsedEvaluateToolRequest {
    tool_name: String,
    turn_key: String,
    slot: i64,
    caller_action_class: Option<ActionClass>,
    caller_reversible: Option<bool>,
    route: ToolRoute,
    target: ActionTarget,
    args: Value,
    input_schema: Option<Value>,
    schema_sha256: Option<String>,
    tool_manifest_sha256: Option<String>,
    credential_id: Option<String>,
    amount: Option<ActionAmount>,
    tainted: bool,
    in_room_handoff: Option<bool>,
    run_id: Option<String>,
    step_id: Option<String>,
    channel: Option<String>,
}

fn parse_evaluate_tool_request(
    raw: Value,
) -> Result<ParsedEvaluateToolRequest, (&'static str, String)> {
    let dto: EvaluateToolRequestDto = serde_json::from_value(raw).map_err(|err| {
        (
            "invalid_tool_evaluate_request",
            format!("Invalid tools/evaluate request: {err}"),
        )
    })?;
    if let (Some(a), Some(b)) = (&dto.tool, &dto.tool_name)
        && a != b
    {
        return Err((
            "invalid_tool_name",
            "Conflicting tool and toolName fields".to_string(),
        ));
    }
    let tool_name = dto
        .tool
        .or(dto.tool_name)
        .filter(|name| !name.trim().is_empty())
        .ok_or_else(|| {
            (
                "invalid_tool_name",
                "tool is required and must be non-empty".to_string(),
            )
        })?;
    let turn_key = match dto.turn_key {
        Some(tk) if tk.trim().is_empty() => {
            return Err(("invalid_turn_key", "turnKey must be non-empty".to_string()));
        }
        Some(tk) => tk,
        None => "turn-default".to_string(),
    };
    let slot = dto.slot.unwrap_or(0);
    if slot < 0 {
        return Err(("invalid_tool_slot", "slot must be >= 0".to_string()));
    }
    let route = dto.route.unwrap_or(ToolRoute::Host);
    let target = match dto.target {
        Some(t) => {
            if t.value.trim().is_empty() {
                return Err((
                    "invalid_target",
                    "target.value must be non-empty".to_string(),
                ));
            }
            ActionTarget {
                kind: t.kind,
                value: t.value,
                url_sha256: t.url_sha256,
                element_sha256: t.element_sha256,
            }
        }
        None => ActionTarget {
            kind: TargetKind::Path,
            value: "workspace".to_string(),
            url_sha256: None,
            element_sha256: None,
        },
    };
    let amount = match dto.amount {
        Some(a) => {
            let currency_bytes: [u8; 3] = a
                .currency
                .as_bytes()
                .try_into()
                .ok()
                .filter(|bytes: &[u8; 3]| bytes.iter().all(u8::is_ascii_alphabetic))
                .ok_or_else(|| {
                    (
                        "invalid_amount",
                        "amount.currency must be a 3-letter ASCII currency code".to_string(),
                    )
                })?;
            Some(ActionAmount {
                currency: currency_bytes,
                minor: a.minor,
            })
        }
        None => None,
    };
    Ok(ParsedEvaluateToolRequest {
        tool_name,
        turn_key,
        slot,
        caller_action_class: dto.action_class,
        caller_reversible: dto.reversible,
        route,
        target,
        args: dto.args.unwrap_or_else(|| json!({})),
        input_schema: dto.input_schema,
        schema_sha256: dto.schema_sha256,
        tool_manifest_sha256: dto.tool_manifest_sha256,
        credential_id: dto.credential_id,
        amount,
        tainted: dto.tainted.unwrap_or(false),
        in_room_handoff: dto.in_room_handoff,
        run_id: dto.run_id,
        step_id: dto.step_id,
        channel: dto.channel,
    })
}

type PathGuardError = (StatusCode, &'static str, String);

fn normalize_lexical_components(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn validate_raw_path_text(raw: &str, empty_code: &'static str) -> Result<(), PathGuardError> {
    if raw.is_empty() || raw.contains('\0') || raw.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Err((
            StatusCode::BAD_REQUEST,
            empty_code,
            "Path must be a non-empty valid path".to_string(),
        ));
    }
    if raw.contains('\\') {
        return Err((
            StatusCode::FORBIDDEN,
            "path_escape",
            "Backslashes are forbidden in path".to_string(),
        ));
    }
    for comp in Path::new(raw).components() {
        match comp {
            Component::ParentDir => {
                return Err((
                    StatusCode::FORBIDDEN,
                    "path_escape",
                    "Parent directory traversal is forbidden".to_string(),
                ));
            }
            Component::Normal(seg) => {
                if let Some(s) = seg.to_str()
                    && FORBIDDEN_SKILL_PATH_SEGMENTS
                        .iter()
                        .any(|f| s.eq_ignore_ascii_case(f))
                {
                    return Err((
                        StatusCode::FORBIDDEN,
                        "forbidden_path_segment",
                        format!("Forbidden path segment '{s}'"),
                    ));
                }
            }
            Component::Prefix(_) | Component::RootDir | Component::CurDir => {}
        }
    }
    Ok(())
}

fn check_existing_dir_no_symlink(path: &Path) -> Result<bool, PathGuardError> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err((
                    StatusCode::FORBIDDEN,
                    "symlink_rejected",
                    format!("Symlink is forbidden in path: {}", path.display()),
                ));
            }
            if !meta.file_type().is_dir() {
                return Err((
                    StatusCode::BAD_REQUEST,
                    "not_a_directory",
                    format!("Expected directory: {}", path.display()),
                ));
            }
            Ok(true)
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err((StatusCode::BAD_REQUEST, "invalid_path", err.to_string())),
    }
}

pub(super) fn default_bots_root(ctx: &Batch3Context<'_>) -> PathBuf {
    desk_storage_root(ctx)
        .map(|(_, canon)| canon.join("bots"))
        .unwrap_or_else(|_| ctx.db.data_dir().unwrap_or(ctx.data_dir).join("bots"))
}

fn desk_storage_root(ctx: &Batch3Context<'_>) -> Result<(PathBuf, PathBuf), PathGuardError> {
    let root = ctx.db.data_dir().unwrap_or(ctx.data_dir);
    if !check_existing_dir_no_symlink(root)? {
        return Err((
            StatusCode::BAD_REQUEST,
            "desk_root_missing",
            format!("Nara root directory not found: {}", root.display()),
        ));
    }
    let canon = fs::canonicalize(root).map_err(|err| {
        (
            StatusCode::BAD_REQUEST,
            "desk_root_invalid",
            err.to_string(),
        )
    })?;
    Ok((root.to_path_buf(), canon))
}

fn resolve_strict_dir_under(
    lex_root: &Path,
    canon_root: &Path,
    raw: &str,
    empty_code: &'static str,
    allow_equal: bool,
    must_exist_dir: bool,
) -> Result<PathBuf, PathGuardError> {
    validate_raw_path_text(raw, empty_code)?;
    let candidate = Path::new(raw);
    let rel = if candidate.is_relative() {
        normalize_lexical_components(candidate)
    } else {
        let norm_cand = normalize_lexical_components(candidate);
        let norm_lex = normalize_lexical_components(lex_root);
        let norm_canon = normalize_lexical_components(canon_root);
        if let Ok(r) = norm_cand.strip_prefix(&norm_lex) {
            r.to_path_buf()
        } else if let Ok(r) = norm_cand.strip_prefix(&norm_canon) {
            r.to_path_buf()
        } else {
            return Err((
                StatusCode::FORBIDDEN,
                "path_escape",
                "Path is outside allowed Nara root".to_string(),
            ));
        }
    };

    let mut cur = canon_root.to_path_buf();
    let mut depth = 0usize;
    for comp in rel.components() {
        match comp {
            Component::CurDir => {}
            Component::Normal(seg) => {
                let Some(seg_str) = seg.to_str() else {
                    return Err((
                        StatusCode::BAD_REQUEST,
                        empty_code,
                        "Path must be valid UTF-8".to_string(),
                    ));
                };
                if FORBIDDEN_SKILL_PATH_SEGMENTS
                    .iter()
                    .any(|f| seg_str.eq_ignore_ascii_case(f))
                {
                    return Err((
                        StatusCode::FORBIDDEN,
                        "forbidden_path_segment",
                        format!("Forbidden path segment '{seg_str}'"),
                    ));
                }
                depth += 1;
                cur.push(seg);
                let exists = check_existing_dir_no_symlink(&cur)?;
                if !exists && must_exist_dir {
                    return Err((
                        StatusCode::BAD_REQUEST,
                        empty_code,
                        format!("Directory does not exist: {}", cur.display()),
                    ));
                }
            }
            _ => {
                return Err((
                    StatusCode::FORBIDDEN,
                    "path_escape",
                    "Path escapes allowed Nara root".to_string(),
                ));
            }
        }
    }

    if !allow_equal && depth == 0 {
        return Err((
            StatusCode::FORBIDDEN,
            "path_escape",
            "Path cannot equal allowed Nara root".to_string(),
        ));
    }

    if check_existing_dir_no_symlink(&cur)? {
        let resolved = fs::canonicalize(&cur)
            .map_err(|err| (StatusCode::BAD_REQUEST, empty_code, err.to_string()))?;
        if !resolved.starts_with(canon_root) || (!allow_equal && resolved == canon_root) {
            return Err((
                StatusCode::FORBIDDEN,
                "path_escape",
                "Canonical path escapes allowed Nara root".to_string(),
            ));
        }
        Ok(resolved)
    } else if must_exist_dir {
        Err((
            StatusCode::BAD_REQUEST,
            empty_code,
            format!("Directory does not exist: {}", cur.display()),
        ))
    } else {
        Ok(cur)
    }
}

fn merge_legacy_board_snapshot(
    mut snapshot: Value,
    bots: Vec<Value>,
    approvals: Vec<Value>,
    global_estop: bool,
) -> Value {
    let summaries: HashMap<String, Value> = snapshot
        .get("bots")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let bot_id = entry.get("botId").and_then(Value::as_str)?;
            Some((bot_id.to_string(), entry.clone()))
        })
        .collect();
    let merged_bots: Vec<Value> = bots
        .into_iter()
        .map(|mut bot| {
            if let Some(obj) = bot.as_object_mut() {
                let bot_id = obj
                    .get("botId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let summary = summaries.get(&bot_id);
                let display_name = obj
                    .get("displayName")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .map(ToString::to_string)
                    .or_else(|| {
                        summary
                            .and_then(|s| s.get("displayName"))
                            .and_then(Value::as_str)
                            .map(ToString::to_string)
                    })
                    .unwrap_or_else(|| bot_id.clone());
                obj.insert("displayName".to_string(), Value::String(display_name));
                obj.insert(
                    "workingCount".to_string(),
                    summary
                        .and_then(|s| s.get("workingCount"))
                        .cloned()
                        .unwrap_or_else(|| json!(0)),
                );
                obj.insert(
                    "needsYouCount".to_string(),
                    summary
                        .and_then(|s| s.get("needsYouCount"))
                        .cloned()
                        .unwrap_or_else(|| json!(0)),
                );
                obj.insert(
                    "activeRing".to_string(),
                    summary
                        .and_then(|s| s.get("activeRing"))
                        .cloned()
                        .unwrap_or(Value::Bool(false)),
                );
                let bot_estopped = obj.get("state").and_then(Value::as_str) == Some("estopped");
                obj.insert(
                    "estopped".to_string(),
                    summary
                        .and_then(|s| s.get("estopped"))
                        .cloned()
                        .unwrap_or(Value::Bool(global_estop || bot_estopped)),
                );
            }
            bot
        })
        .collect();
    if let Some(obj) = snapshot.as_object_mut() {
        obj.insert("items".to_string(), Value::Array(merged_bots.clone()));
        obj.insert("bots".to_string(), Value::Array(merged_bots));
        obj.insert("approvals".to_string(), Value::Array(approvals));
    }
    snapshot
}

fn json_strings_clean(val: &Value) -> bool {
    match val {
        Value::String(s) => af_redact::inspect_text_clean(s).is_ok(),
        Value::Array(items) => items.iter().all(json_strings_clean),
        Value::Object(map) => map
            .iter()
            .all(|(k, v)| af_redact::inspect_text_clean(k).is_ok() && json_strings_clean(v)),
        Value::Null | Value::Bool(_) | Value::Number(_) => true,
    }
}

fn hill_climb_eval_locks() -> &'static StdMutex<HashMap<PathBuf, Arc<tokio::sync::Mutex<()>>>> {
    static LOCKS: OnceLock<StdMutex<HashMap<PathBuf, Arc<tokio::sync::Mutex<()>>>>> =
        OnceLock::new();
    LOCKS.get_or_init(|| StdMutex::new(HashMap::new()))
}

fn lock_for_eval_root(eval_root: &Path) -> Arc<tokio::sync::Mutex<()>> {
    let key = eval_root.to_path_buf();
    let mut guard = hill_climb_eval_locks()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    Arc::clone(
        guard
            .entry(key)
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(()))),
    )
}

fn strip_eval_root_prefix(
    lex_root: &Path,
    canon_root: &Path,
    eval_lex_root: &Path,
    eval_canon_root: Option<&Path>,
    raw: &str,
    empty_code: &'static str,
) -> Result<PathBuf, PathGuardError> {
    validate_raw_path_text(raw, empty_code)?;
    let candidate = Path::new(raw);
    let rel_from_eval = if candidate.is_relative() {
        let norm_rel = normalize_lexical_components(candidate);
        norm_rel
            .strip_prefix("skill-eval-loop")
            .map(Path::to_path_buf)
            .map_err(|_| {
                (
                    StatusCode::FORBIDDEN,
                    "path_escape",
                    "Path must stay inside skill-eval-loop".to_string(),
                )
            })?
    } else {
        let norm_cand = normalize_lexical_components(candidate);
        let norm_eval_lex = normalize_lexical_components(eval_lex_root);
        let norm_lex = normalize_lexical_components(lex_root);
        let norm_canon = normalize_lexical_components(canon_root);
        if let Ok(r) = norm_cand.strip_prefix(&norm_eval_lex) {
            r.to_path_buf()
        } else if let Some(ec) = eval_canon_root
            && let Ok(r) = norm_cand.strip_prefix(normalize_lexical_components(ec))
        {
            r.to_path_buf()
        } else if let Ok(r) = norm_cand.strip_prefix(&norm_lex) {
            r.strip_prefix("skill-eval-loop")
                .map(Path::to_path_buf)
                .map_err(|_| {
                    (
                        StatusCode::FORBIDDEN,
                        "path_escape",
                        "Path must stay inside skill-eval-loop".to_string(),
                    )
                })?
        } else if let Ok(r) = norm_cand.strip_prefix(&norm_canon) {
            r.strip_prefix("skill-eval-loop")
                .map(Path::to_path_buf)
                .map_err(|_| {
                    (
                        StatusCode::FORBIDDEN,
                        "path_escape",
                        "Path must stay inside skill-eval-loop".to_string(),
                    )
                })?
        } else {
            return Err((
                StatusCode::FORBIDDEN,
                "path_escape",
                "Path is outside allowed skill-eval-loop root".to_string(),
            ));
        }
    };
    Ok(rel_from_eval)
}

fn resolve_eval_file_under(
    lex_root: &Path,
    canon_root: &Path,
    raw: &str,
    empty_code: &'static str,
    require_subdir: bool,
) -> Result<(PathBuf, PathBuf), PathGuardError> {
    let eval_lex_root = lex_root.join("skill-eval-loop");
    let eval_raw_root = canon_root.join("skill-eval-loop");
    let eval_lex_exists = check_existing_dir_no_symlink(&eval_lex_root)?;
    let eval_canon_opt = if check_existing_dir_no_symlink(&eval_raw_root)? {
        let resolved = fs::canonicalize(&eval_raw_root)
            .map_err(|err| (StatusCode::BAD_REQUEST, empty_code, err.to_string()))?;
        if !resolved.starts_with(canon_root) || resolved == canon_root {
            return Err((
                StatusCode::FORBIDDEN,
                "path_escape",
                "Canonical skill-eval-loop path escapes allowed Nara root".to_string(),
            ));
        }
        Some(resolved)
    } else {
        None
    };

    let rel = strip_eval_root_prefix(
        lex_root,
        canon_root,
        &eval_lex_root,
        eval_canon_opt.as_deref(),
        raw,
        empty_code,
    )?;

    let mut comps: Vec<&std::ffi::OsStr> = Vec::new();
    for comp in rel.components() {
        match comp {
            Component::CurDir => {}
            Component::Normal(seg) => comps.push(seg),
            _ => {
                return Err((
                    StatusCode::FORBIDDEN,
                    "path_escape",
                    "Path escapes allowed skill-eval-loop root".to_string(),
                ));
            }
        }
    }
    let Some((file_name, parent_segs)) = comps.split_last() else {
        return Err((
            StatusCode::FORBIDDEN,
            "path_escape",
            "File path cannot equal skill-eval-loop root".to_string(),
        ));
    };
    if require_subdir {
        if parent_segs.is_empty() {
            return Err((
                StatusCode::FORBIDDEN,
                "path_escape",
                "Skill path must reside in a subdirectory under skill-eval-loop".to_string(),
            ));
        }
        if parent_segs
            .first()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.eq_ignore_ascii_case("runs") || s.eq_ignore_ascii_case("tmp"))
        {
            return Err((
                StatusCode::FORBIDDEN,
                "path_escape",
                "Skill path cannot target runs or tmp directories".to_string(),
            ));
        }
    }

    let Some(eval_canon) = eval_canon_opt else {
        return Err((
            StatusCode::BAD_REQUEST,
            empty_code,
            "Input file does not exist.".to_string(),
        ));
    };
    if !eval_lex_exists {
        return Err((
            StatusCode::BAD_REQUEST,
            empty_code,
            "Input file does not exist.".to_string(),
        ));
    }

    let parent_dir = if parent_segs.is_empty() {
        eval_canon.clone()
    } else {
        let mut rel_parent = PathBuf::new();
        for seg in parent_segs {
            rel_parent.push(seg);
        }
        let parent_raw = rel_parent.to_string_lossy().replace('\\', "/");
        resolve_strict_dir_under(
            &eval_lex_root,
            &eval_canon,
            &parent_raw,
            empty_code,
            false,
            true,
        )
        .map_err(|(status, code, msg)| {
            if status == StatusCode::BAD_REQUEST {
                (
                    status,
                    code,
                    "Input directory does not exist under skill-eval-loop.".to_string(),
                )
            } else {
                (status, code, msg)
            }
        })?
    };

    let file_path = parent_dir.join(file_name);
    let meta = fs::symlink_metadata(&file_path).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            (
                StatusCode::BAD_REQUEST,
                empty_code,
                "Input file does not exist.".to_string(),
            )
        } else {
            (
                StatusCode::BAD_REQUEST,
                empty_code,
                "Failed to inspect input file.".to_string(),
            )
        }
    })?;
    if meta.file_type().is_symlink() {
        return Err((
            StatusCode::FORBIDDEN,
            "symlink_rejected",
            "Symlink is forbidden in input path.".to_string(),
        ));
    }
    if !meta.file_type().is_file() {
        return Err((
            StatusCode::BAD_REQUEST,
            empty_code,
            "Expected a regular input file.".to_string(),
        ));
    }
    let resolved = fs::canonicalize(&file_path).map_err(|_| {
        (
            StatusCode::BAD_REQUEST,
            empty_code,
            "Failed to resolve input file.".to_string(),
        )
    })?;
    if !resolved.starts_with(&eval_canon) || resolved == eval_canon {
        return Err((
            StatusCode::FORBIDDEN,
            "path_escape",
            "Canonical file path escapes allowed skill-eval-loop root".to_string(),
        ));
    }
    Ok((resolved, eval_canon))
}

fn check_adjacent_benchmark_seal(
    benchmark_path: &Path,
    eval_canon: &Path,
) -> Result<(), PathGuardError> {
    let mut os = benchmark_path.as_os_str().to_os_string();
    os.push(".sha256");
    let adj_seal = PathBuf::from(os);
    match fs::symlink_metadata(&adj_seal) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err((
                    StatusCode::FORBIDDEN,
                    "symlink_rejected",
                    "Symlink is forbidden in benchmark seal path.".to_string(),
                ));
            }
            if !meta.file_type().is_file() {
                return Err((
                    StatusCode::BAD_REQUEST,
                    "invalid_seal_path",
                    "Adjacent benchmark seal must be a regular file.".to_string(),
                ));
            }
            let resolved = fs::canonicalize(&adj_seal).map_err(|_| {
                (
                    StatusCode::BAD_REQUEST,
                    "invalid_seal_path",
                    "Failed to resolve adjacent benchmark seal.".to_string(),
                )
            })?;
            if !resolved.starts_with(eval_canon) || resolved == eval_canon {
                return Err((
                    StatusCode::FORBIDDEN,
                    "path_escape",
                    "Adjacent benchmark seal escapes allowed skill-eval-loop root.".to_string(),
                ));
            }
            Ok(())
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err((
            StatusCode::BAD_REQUEST,
            "invalid_seal_path",
            "Failed to inspect adjacent benchmark seal.".to_string(),
        )),
    }
}

fn resolve_skill_eval_loop_bin() -> Option<PathBuf> {
    if let Some(raw) = std::env::var_os("AF_SKILL_EVAL_LOOP_BIN")
        && !raw.is_empty()
    {
        let p = PathBuf::from(raw);
        if p.is_file() {
            return Some(p);
        }
    }
    if let Ok(curr_exe) = std::env::current_exe()
        && let Some(exe_dir) = curr_exe.parent()
    {
        for candidate in [
            exe_dir.join("af-skill-eval-loop"),
            exe_dir
                .parent()
                .map(|p| p.join("af-skill-eval-loop"))
                .unwrap_or_default(),
            exe_dir
                .parent()
                .map(|p| p.join("Resources").join("bin").join("af-skill-eval-loop"))
                .unwrap_or_default(),
        ] {
            if !candidate.as_os_str().is_empty() && candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn is_valid_hill_climb_skill_id(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= 128
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        && !raw.contains("..")
}

enum ResolvedSkillSource {
    ExistingFile(PathBuf),
    BundledFiles(&'static [(&'static str, &'static [u8])]),
}

struct TempDirCleanup(Option<PathBuf>);

impl Drop for TempDirCleanup {
    fn drop(&mut self) {
        if let Some(dir) = self.0.take() {
            let _ = fs::remove_dir_all(dir);
        }
    }
}

fn validate_bundled_rel_path(rel_raw: &str) -> Result<PathBuf, PathGuardError> {
    if rel_raw.is_empty() || rel_raw.contains('\0') || rel_raw.contains('\\') {
        return Err((
            StatusCode::BAD_REQUEST,
            "invalid_skill_path",
            "Bundled skill file path is invalid.".to_string(),
        ));
    }
    let rel = Path::new(rel_raw);
    if rel.is_absolute() {
        return Err((
            StatusCode::FORBIDDEN,
            "path_escape",
            "Bundled skill file path must be relative.".to_string(),
        ));
    }
    let mut clean = PathBuf::new();
    for comp in rel.components() {
        match comp {
            std::path::Component::Normal(seg) => clean.push(seg),
            std::path::Component::ParentDir
            | std::path::Component::RootDir
            | std::path::Component::Prefix(_) => {
                return Err((
                    StatusCode::FORBIDDEN,
                    "path_escape",
                    "Bundled skill file path escapes temporary directory.".to_string(),
                ));
            }
            std::path::Component::CurDir => {
                return Err((
                    StatusCode::BAD_REQUEST,
                    "invalid_skill_path",
                    "Bundled skill file path contains invalid relative segment.".to_string(),
                ));
            }
        }
    }
    if clean.as_os_str().is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            "invalid_skill_path",
            "Bundled skill file path is empty.".to_string(),
        ));
    }
    Ok(clean)
}

fn prepare_bundled_skill_tmp_dir(eval_canon: &Path) -> Result<PathBuf, PathGuardError> {
    let eval_resolved = fs::canonicalize(eval_canon).map_err(|err| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "hill_climb_exec_failed",
            format!("Failed to resolve skill-eval-loop root: {err}"),
        )
    })?;
    let tmp_parent = eval_resolved.join("tmp");
    let exists = check_existing_dir_no_symlink(&tmp_parent).map_err(|(st, code, _)| {
        let msg = if code == "symlink_rejected" {
            "Symlink is forbidden in temporary skill parent directory.".to_string()
        } else {
            "Invalid temporary skill parent directory.".to_string()
        };
        (st, code, msg)
    })?;
    if !exists {
        fs::create_dir(&tmp_parent).map_err(|err| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "hill_climb_exec_failed",
                format!("Failed to prepare temporary skill parent dir: {err}"),
            )
        })?;
    }
    let tmp_parent_canon = fs::canonicalize(&tmp_parent).map_err(|err| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "hill_climb_exec_failed",
            format!("Failed to canonicalize temporary skill parent dir: {err}"),
        )
    })?;
    if !tmp_parent_canon.starts_with(&eval_resolved) || tmp_parent_canon == eval_resolved {
        return Err((
            StatusCode::FORBIDDEN,
            "path_escape",
            "Temporary skill parent escapes skill-eval-loop root.".to_string(),
        ));
    }
    let tmp_dir = tmp_parent_canon.join(new_uuid());
    fs::create_dir(&tmp_dir).map_err(|err| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "hill_climb_exec_failed",
            format!("Failed to prepare temporary skill dir: {err}"),
        )
    })?;
    Ok(tmp_dir)
}

fn materialize_bundled_skill_files(
    eval_root: &Path,
    tmp_dir: &Path,
    files: &[(&str, &[u8])],
) -> Result<PathBuf, PathGuardError> {
    let eval_canon = fs::canonicalize(eval_root).map_err(|err| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "hill_climb_exec_failed",
            format!("Failed to resolve skill-eval-loop root: {err}"),
        )
    })?;
    let tmp_meta = fs::symlink_metadata(tmp_dir).map_err(|err| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "hill_climb_exec_failed",
            format!("Failed to inspect temporary skill dir: {err}"),
        )
    })?;
    if tmp_meta.file_type().is_symlink() {
        return Err((
            StatusCode::FORBIDDEN,
            "symlink_rejected",
            "Symlink is forbidden in temporary skill directory.".to_string(),
        ));
    }
    let tmp_canon = fs::canonicalize(tmp_dir).map_err(|err| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "hill_climb_exec_failed",
            format!("Failed to resolve temporary skill dir: {err}"),
        )
    })?;
    if !tmp_canon.starts_with(&eval_canon) || tmp_canon == eval_canon {
        return Err((
            StatusCode::FORBIDDEN,
            "path_escape",
            "Temporary skill directory escapes skill-eval-loop root.".to_string(),
        ));
    }
    let mut skill_md_path: Option<PathBuf> = None;
    for (rel_raw, bytes) in files {
        let rel = validate_bundled_rel_path(rel_raw)?;
        let mut cur_dir = tmp_canon.clone();
        if let Some(parent) = rel.parent() {
            for seg in parent.components() {
                cur_dir.push(seg);
                match fs::symlink_metadata(&cur_dir) {
                    Ok(meta) => {
                        if meta.file_type().is_symlink() {
                            return Err((
                                StatusCode::FORBIDDEN,
                                "symlink_rejected",
                                "Symlink is forbidden in bundled skill subdirectory.".to_string(),
                            ));
                        }
                        if !meta.file_type().is_dir() {
                            return Err((
                                StatusCode::BAD_REQUEST,
                                "invalid_skill_path",
                                "Bundled skill parent path is not a directory.".to_string(),
                            ));
                        }
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                        fs::create_dir(&cur_dir).map_err(|mkdir_err| {
                            (
                                StatusCode::INTERNAL_SERVER_ERROR,
                                "hill_climb_exec_failed",
                                format!("Failed to create bundled skill dir: {mkdir_err}"),
                            )
                        })?;
                    }
                    Err(err) => {
                        return Err((
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "hill_climb_exec_failed",
                            format!("Failed to inspect bundled skill dir: {err}"),
                        ));
                    }
                }
            }
        }
        let parent_canon = fs::canonicalize(&cur_dir).map_err(|err| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "hill_climb_exec_failed",
                format!("Failed to canonicalize bundled skill dir: {err}"),
            )
        })?;
        if !parent_canon.starts_with(&tmp_canon) {
            return Err((
                StatusCode::FORBIDDEN,
                "path_escape",
                "Bundled skill path escapes temporary directory.".to_string(),
            ));
        }
        let file_name = rel.file_name().ok_or_else(|| {
            (
                StatusCode::BAD_REQUEST,
                "invalid_skill_path",
                "Bundled skill file path is missing file name.".to_string(),
            )
        })?;
        let dest = parent_canon.join(file_name);
        match fs::symlink_metadata(&dest) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err((
                    StatusCode::FORBIDDEN,
                    "symlink_rejected",
                    "Symlink target is forbidden for bundled skill file.".to_string(),
                ));
            }
            Ok(meta) if !meta.file_type().is_file() => {
                return Err((
                    StatusCode::BAD_REQUEST,
                    "invalid_skill_path",
                    "Bundled skill file target is not a regular file.".to_string(),
                ));
            }
            Ok(_) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                return Err((
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "hill_climb_exec_failed",
                    format!("Failed to inspect bundled skill target: {err}"),
                ));
            }
        }
        fs::write(&dest, bytes).map_err(|err| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "hill_climb_exec_failed",
                format!("Failed to write bundled skill file: {err}"),
            )
        })?;
        if *rel_raw == "SKILL.md" {
            skill_md_path = Some(dest);
        }
    }
    skill_md_path.ok_or_else(|| {
        (
            StatusCode::BAD_REQUEST,
            "missing_hill_climb_inputs",
            "Bundled skill release is missing SKILL.md.".to_string(),
        )
    })
}

async fn handle_post_hill_climb_runs(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    if !crate::http_primitives::is_owner_approval_actor(ctx.actor) {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "owner_approval_required",
            "Only a desktop owner or ssh-attach session may run hill-climb evaluations.",
        );
    }
    if ctx.host_state.current_mode() == crate::config::HostMode::BootHold {
        return crate::boot_hold::boot_hold_response(ctx.csp_host, ctx.skip_csp);
    }
    let body = match ctx.parse_json_or_empty() {
        Ok(v) => v,
        Err(r) => return *r,
    };

    if body.get("liveLlm").and_then(Value::as_bool) == Some(true)
        || body
            .get("layer")
            .and_then(Value::as_i64)
            .is_some_and(|layer| layer != 0)
    {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "offline_layer_zero_required",
            "HillClimb API only executes offline Layer 0 evaluations without paid LLM calls.",
        );
    }

    let max_rounds = match body.get("maxRounds") {
        None | Some(Value::Null) => crate::hill_climb_value::MAX_HILL_ROUNDS_CAP,
        Some(v) => {
            let Some(n) = v.as_u64().and_then(|n| u32::try_from(n).ok()) else {
                return ctx.err(
                    StatusCode::BAD_REQUEST,
                    "invalid_max_rounds",
                    "maxRounds must be an integer between 1 and 3.",
                );
            };
            if n == 0 || n > crate::hill_climb_value::MAX_HILL_ROUNDS_CAP {
                return ctx.err(
                    StatusCode::BAD_REQUEST,
                    "invalid_max_rounds",
                    "maxRounds must be between 1 and 3.",
                );
            }
            n
        }
    };

    let candidate_raws: Vec<String> = match body.get("candidatePaths") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(arr)) => {
            if arr.len() > crate::hill_climb_value::MAX_HILL_ROUNDS_CAP as usize {
                return ctx.err(
                    StatusCode::BAD_REQUEST,
                    "invalid_candidates",
                    "At most 3 candidatePaths are allowed.",
                );
            }
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                let Some(s) = item.as_str().map(str::trim).filter(|s| !s.is_empty()) else {
                    return ctx.err(
                        StatusCode::BAD_REQUEST,
                        "invalid_candidates",
                        "candidatePaths entries must be non-empty strings.",
                    );
                };
                out.push(s.to_string());
            }
            out
        }
        Some(_) => {
            return ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_candidates",
                "candidatePaths must be an array of paths.",
            );
        }
    };

    let skill_id_opt = body
        .get("skillId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    if let Some(ref sid) = skill_id_opt
        && !is_valid_hill_climb_skill_id(sid)
    {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_skill_id",
            "skillId contains unsupported characters.",
        );
    }

    let skill_path_raw = body
        .get("skillPath")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let benchmark_path_raw = body
        .get("benchmarkPath")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    let (lex_root, canon_root) = match desk_storage_root(ctx) {
        Ok(pair) => pair,
        Err((status, code, msg)) => return ctx.err(status, code, &msg),
    };

    let skill_source = if let Some(ref raw) = skill_path_raw {
        match resolve_eval_file_under(
            &lex_root,
            &canon_root,
            raw,
            "missing_hill_climb_inputs",
            true,
        ) {
            Ok((p, _)) => ResolvedSkillSource::ExistingFile(p),
            Err((status, code, msg)) => return ctx.err(status, code, &msg),
        }
    } else if let Some(ref sid) = skill_id_opt {
        let local_rel = format!("skill-eval-loop/inputs/{sid}/SKILL.md");
        match resolve_eval_file_under(
            &lex_root,
            &canon_root,
            &local_rel,
            "missing_hill_climb_inputs",
            true,
        ) {
            Ok((p, _)) => ResolvedSkillSource::ExistingFile(p),
            Err((status, code, msg)) if status == StatusCode::FORBIDDEN => {
                return ctx.err(status, code, &msg);
            }
            Err(_) => {
                if let Some(rel) = af_skill_bundle::registry::reviewed_releases()
                    .ok()
                    .and_then(|list| {
                        list.iter()
                            .filter(|r| r.id == *sid && !r.release.purged && !r.release.revoked)
                            .max_by(|a, b| {
                                compare_stable_first(&a.release.version, &b.release.version)
                            })
                    })
                    .filter(|rel| !rel.files.is_empty())
                {
                    ResolvedSkillSource::BundledFiles(rel.files.as_slice())
                } else {
                    return ctx.err(
                        StatusCode::BAD_REQUEST,
                        "missing_hill_climb_inputs",
                        "skillPath or a known skillId with local skill inputs is required.",
                    );
                }
            }
        }
    } else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "missing_hill_climb_inputs",
            "skillPath and benchmarkPath (under skill-eval-loop) are required.",
        );
    };

    let (benchmark_path, eval_canon) = if let Some(ref raw) = benchmark_path_raw {
        match resolve_eval_file_under(
            &lex_root,
            &canon_root,
            raw,
            "missing_hill_climb_inputs",
            false,
        ) {
            Ok(pair) => pair,
            Err((status, code, msg)) => return ctx.err(status, code, &msg),
        }
    } else if let Some(ref sid) = skill_id_opt {
        let cand_a = format!("skill-eval-loop/inputs/{sid}.benchmark.json");
        let cand_b = format!("skill-eval-loop/benchmarks/{sid}.benchmark.json");
        match resolve_eval_file_under(
            &lex_root,
            &canon_root,
            &cand_a,
            "missing_hill_climb_inputs",
            false,
        ) {
            Ok(pair) => pair,
            Err((status, code, msg)) if status == StatusCode::FORBIDDEN => {
                return ctx.err(status, code, &msg);
            }
            Err(_) => {
                match resolve_eval_file_under(
                    &lex_root,
                    &canon_root,
                    &cand_b,
                    "missing_hill_climb_inputs",
                    false,
                ) {
                    Ok(pair) => pair,
                    Err((status, code, msg)) if status == StatusCode::FORBIDDEN => {
                        return ctx.err(status, code, &msg);
                    }
                    Err(_) => {
                        return ctx.err(
                            StatusCode::BAD_REQUEST,
                            "missing_hill_climb_inputs",
                            "benchmarkPath (under skill-eval-loop) is required.",
                        );
                    }
                }
            }
        }
    } else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "missing_hill_climb_inputs",
            "benchmarkPath (under skill-eval-loop) is required.",
        );
    };

    let seal_path = match body
        .get("sealPath")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => {
            match resolve_eval_file_under(&lex_root, &canon_root, raw, "invalid_seal_path", false) {
                Ok((p, _)) => Some(p),
                Err((status, code, msg)) => return ctx.err(status, code, &msg),
            }
        }
        None => {
            if let Err((status, code, msg)) =
                check_adjacent_benchmark_seal(&benchmark_path, &eval_canon)
            {
                return ctx.err(status, code, &msg);
            }
            None
        }
    };

    let traces_path = match body
        .get("tracesPath")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(raw) => {
            match resolve_eval_file_under(&lex_root, &canon_root, raw, "invalid_traces_path", false)
            {
                Ok((p, _)) => Some(p),
                Err((status, code, msg)) => return ctx.err(status, code, &msg),
            }
        }
        None => None,
    };

    let mut candidate_paths = Vec::with_capacity(candidate_raws.len());
    for raw in &candidate_raws {
        match resolve_eval_file_under(&lex_root, &canon_root, raw, "invalid_candidates", true) {
            Ok((p, _)) => candidate_paths.push(p),
            Err((status, code, msg)) => return ctx.err(status, code, &msg),
        }
    }

    let Some(runner_bin) = resolve_skill_eval_loop_bin() else {
        return ctx.err(
            StatusCode::SERVICE_UNAVAILABLE,
            "skill_eval_runner_unavailable",
            "af-skill-eval-loop runner binary is not available on this host.",
        );
    };

    let eval_lock = lock_for_eval_root(&eval_canon);
    let _eval_guard = eval_lock.lock().await;

    let runs_dir = eval_canon.join("runs");
    if let Err(err) = fs::create_dir_all(&runs_dir) {
        return ctx.err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "hill_climb_exec_failed",
            &format!("Failed to prepare runs directory: {err}"),
        );
    }

    let mut temp_skill_cleanup = TempDirCleanup(None);
    let skill_path = match skill_source {
        ResolvedSkillSource::ExistingFile(p) => p,
        ResolvedSkillSource::BundledFiles(files) => {
            let tmp_dir = match prepare_bundled_skill_tmp_dir(&eval_canon) {
                Ok(dir) => dir,
                Err((status, code, msg)) => return ctx.err(status, code, &msg),
            };
            temp_skill_cleanup.0 = Some(tmp_dir.clone());
            match materialize_bundled_skill_files(&eval_canon, &tmp_dir, files) {
                Ok(entry_skill) => entry_skill,
                Err((status, code, msg)) => return ctx.err(status, code, &msg),
            }
        }
    };

    let run_slug = skill_id_opt
        .as_deref()
        .filter(|s| is_valid_hill_climb_skill_id(s))
        .unwrap_or("skill");
    let run_stamp = chrono::Utc::now().format("%Y%m%dT%H%M%SZ");
    let short_id = new_uuid().chars().take(8).collect::<String>();
    let output_path = runs_dir.join(format!("{run_stamp}-{run_slug}-{short_id}.json"));
    let ledger_path = eval_canon.join("rounds-ledger.json");

    let mut cmd = tokio::process::Command::new(&runner_bin);
    crate::publish_credential::strip_publish_credential_env(&mut cmd);
    cmd.kill_on_drop(true)
        .env_remove("CI")
        .arg("hill-climb")
        .arg("--skill")
        .arg(&skill_path)
        .arg("--benchmark")
        .arg(&benchmark_path)
        .arg("--max-rounds")
        .arg(max_rounds.to_string())
        .arg("--ledger")
        .arg(&ledger_path)
        .arg("--layer")
        .arg("0")
        .arg("--format")
        .arg("json")
        .arg("--output")
        .arg(&output_path);
    if let Some(ref seal) = seal_path {
        cmd.arg("--seal").arg(seal);
    }
    if let Some(ref traces) = traces_path {
        cmd.arg("--traces").arg(traces);
    }
    if !candidate_paths.is_empty() {
        cmd.arg("--candidates");
        for cand in &candidate_paths {
            cmd.arg(cand);
        }
    }

    let exec_result = tokio::time::timeout(std::time::Duration::from_secs(30), cmd.output()).await;
    drop(temp_skill_cleanup);

    let output = match exec_result {
        Ok(Ok(out)) => out,
        Ok(Err(err)) => {
            let _ = fs::remove_file(&output_path);
            return ctx.err(
                StatusCode::BAD_GATEWAY,
                "hill_climb_exec_failed",
                &format!("Failed to execute af-skill-eval-loop: {err}"),
            );
        }
        Err(_) => {
            let _ = fs::remove_file(&output_path);
            return ctx.err(
                StatusCode::GATEWAY_TIMEOUT,
                "hill_climb_exec_failed",
                "af-skill-eval-loop execution timed out.",
            );
        }
    };

    let exit_code = output.status.code().unwrap_or(-1);
    if let Ok(raw_report) = fs::read_to_string(&output_path)
        && let Ok(val) = serde_json::from_str::<Value>(&raw_report)
    {
        if !json_strings_clean(&val) {
            let _ = fs::remove_file(&output_path);
            return ctx.err(
                StatusCode::UNPROCESSABLE_ENTITY,
                "secret_redaction_failed",
                "Refused to return or retain hill-climb report containing unredacted secrets.",
            );
        }
        if let Some(summary) =
            crate::hill_climb_value::parse_hill_climb_run_value(&output_path, &val)
        {
            let payload = json!({
                "run": summary,
                "exitCode": exit_code,
            });
            let resp = crate::hill_climb_value::encode_clean_hill_climb_json(
                StatusCode::CREATED,
                &payload,
                ctx.csp_host,
                ctx.skip_csp,
            );
            if resp.status() == StatusCode::UNPROCESSABLE_ENTITY {
                let _ = fs::remove_file(&output_path);
            }
            return resp;
        }
    }

    let _ = fs::remove_file(&output_path);
    let stderr_clean =
        redact_sensitive_text_untruncated(String::from_utf8_lossy(&output.stderr).trim());
    let candidate_msg: String = stderr_clean.chars().take(240).collect();
    let msg = if candidate_msg.is_empty() || af_redact::inspect_text_clean(&candidate_msg).is_err()
    {
        format!("af-skill-eval-loop exited with status {exit_code}")
    } else {
        candidate_msg
    };
    ctx.err(StatusCode::BAD_REQUEST, "hill_climb_exec_failed", &msg)
}

const MAX_RETAINED_BACKUPS: usize = 10;

fn prune_old_backup_files(backups_dir: &std::path::Path, keep_latest: usize) {
    let Ok(entries) = fs::read_dir(backups_dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, std::path::PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let name = path.file_name()?.to_str()?;
            if !name.starts_with("backup-") || !name.ends_with(".db") || !path.is_file() {
                return None;
            }
            let modified = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .unwrap_or(std::time::UNIX_EPOCH);
            Some((modified, path))
        })
        .collect();
    if files.len() <= keep_latest {
        return;
    }
    files.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    for (_, old_path) in files.into_iter().skip(keep_latest) {
        let _ = fs::remove_file(old_path);
    }
}

fn browser_ops_missing_dependency_response(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    crate::capability::unavailable_response_with_message(
        crate::capability::Capability::BotsBrowser,
        crate::capability::Reason::MissingDependency,
        "Headless browser binary is unavailable for bot browser runs.",
        ctx.csp_host,
        ctx.skip_csp,
    )
}

pub(crate) fn room_runner_runtime(ctx: &Batch3Context<'_>) -> RoomRunnerRuntime {
    RoomRunnerRuntime {
        db: Arc::clone(ctx.db),
        state: Arc::clone(&ctx.state.bot),
        realtime: Arc::clone(ctx.realtime),
        data_dir: ctx.data_dir.to_path_buf(),
    }
}

fn json_no_store_response(mut resp: Response<Full<Bytes>>) -> Response<Full<Bytes>> {
    resp.headers_mut().insert(
        http::header::CACHE_CONTROL,
        http::HeaderValue::from_static("no-store"),
    );
    resp
}

fn direct_api_budget_json(snapshot: &af_desk_db::DirectApiBudgetSnapshot) -> Value {
    json!({
        "botId": snapshot.bot_id,
        "capMicroUsd": snapshot.cap_micro_usd,
        "active": snapshot.active,
        "budgetLocked": snapshot.budget_locked,
        "revision": snapshot.revision,
        "reservedMicroUsd": snapshot.reserved_micro_usd,
        "unknownMicroUsd": snapshot.unknown_micro_usd,
        "settledMicroUsd": snapshot.settled_micro_usd,
        "remainingMicroUsd": snapshot.remaining_micro_usd,
        "updatedAt": snapshot.updated_at,
    })
}

fn parse_direct_api_budget_put(body: &Value) -> Result<(i64, bool, i64), &'static str> {
    let Some(obj) = body.as_object() else {
        return Err("Request body must be a JSON object");
    };
    if obj
        .keys()
        .any(|key| !matches!(key.as_str(), "capMicroUsd" | "active" | "expectedRevision"))
    {
        return Err("Direct API budget accepts only capMicroUsd, active, expectedRevision");
    }
    let Some(cap_micro_usd) = obj.get("capMicroUsd").and_then(Value::as_i64) else {
        return Err("capMicroUsd must be an integer");
    };
    if cap_micro_usd < 0 {
        return Err("capMicroUsd must be non-negative");
    }
    let Some(active) = obj.get("active").and_then(Value::as_bool) else {
        return Err("active must be a boolean");
    };
    let Some(expected_revision) = obj.get("expectedRevision").and_then(Value::as_i64) else {
        return Err("expectedRevision must be an integer");
    };
    if expected_revision < 0 {
        return Err("expectedRevision must be non-negative");
    }
    Ok((cap_micro_usd, active, expected_revision))
}

async fn check_bot_agy_read_only(
    ctx: &Batch3Context<'_>,
    bot_id: &str,
    provider_override: Option<&str>,
    context: crate::providers::BotTurnContext,
    b1: &crate::batch1_context::Batch1Context<'_>,
) -> Result<(), Box<Response<Full<Bytes>>>> {
    let bid = bot_id.to_string();
    let prov = provider_override.map(ToString::to_string);
    let direct_api = Arc::clone(&ctx.state.bot.direct_api);
    let data_dir = ctx.data_dir.to_path_buf();
    let is_owner = crate::http_primitives::is_owner_approval_actor(ctx.actor);
    match run_db(ctx.db, move |db| {
        let probe_data =
            direct_api.probe_snapshot(Some(db), Some(&data_dir), Some(direct_api.keystore()));
        let probe = crate::capability::ProbeCtx::default().with_direct_api(probe_data);
        crate::bot_chat_runner::bot_turn_provider_rejection_with_probe(
            db,
            &bid,
            prov.as_deref(),
            context,
            None,
            &probe,
            is_owner,
        )
    })
    .await
    {
        Ok(Some(err)) => Err(Box::new(crate::providers::capability_error_response(
            Some(ctx.data_dir),
            &err,
            ctx.csp_host,
            ctx.skip_csp,
        ))),
        Ok(None) => Ok(()),
        Err(err) => Err(Box::new(db_error_response(err, b1))),
    }
}

fn agy_ro_conflict(err: &crate::providers::ProviderError) -> af_desk_db::DbError {
    match err {
        crate::providers::ProviderError::CapabilityUnavailable {
            capability,
            reason,
            message,
        } if *capability != crate::capability::Capability::ProvidersAgyReadOnly => {
            af_desk_db::DbError::CapabilityUnavailable {
                capability: *capability,
                reason: *reason,
                message: message.clone(),
            }
        }
        _ => af_desk_db::DbError::Conflict {
            code: crate::providers::CAPABILITY_UNAVAILABLE_CODE,
            message: err.message(),
        },
    }
}

fn ensure_room_provider_support(
    db: &af_desk_db::DeskDb,
    room: &Value,
    room_id: Option<&str>,
    opening: crate::room_runner::RoomOpening<'_>,
) -> Result<(), af_desk_db::DbError> {
    if let Some(err) = crate::room_runner::room_opening_rejection(db, room, room_id, opening)? {
        return Err(agy_ro_conflict(&err));
    }
    Ok(())
}

pub(super) fn direct_chat_error(
    err: af_desk_db::DbError,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    match err {
        af_desk_db::DbError::Conflict {
            code: "delegation_agy_read_only",
            message,
        } => crate::providers::agy_read_only_unavailable_response_with_message(
            Some(ctx.data_dir),
            &message,
            ctx.csp_host,
            ctx.skip_csp,
        ),
        err => db_error_response(err, &ctx.as_batch1()),
    }
}

fn is_owner_room_message(body: &Value) -> bool {
    let has_bot_sender = ["senderBotId", "botId", "authorBotId"]
        .iter()
        .any(|k| body[*k].as_str().is_some_and(|v| !v.trim().is_empty()));
    let origin_is_owner = match body.get("originClass") {
        None | Some(Value::Null) => true,
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            trimmed.is_empty() || trimmed.eq_ignore_ascii_case("owner")
        }
        Some(_) => false,
    };
    let handoff = body.get("handoff").and_then(Value::as_bool) == Some(true);
    let auto_run = body.get("autoRun").and_then(Value::as_bool).unwrap_or(true);
    !has_bot_sender && origin_is_owner && !handoff && auto_run
}

fn has_non_empty_advance_content(body: &Value) -> bool {
    body.get("content")
        .or_else(|| body.get("brief"))
        .or_else(|| body.get("message"))
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty())
}

fn parse_room_reply_target(body: &Value) -> Result<RoomReplyTarget, (&'static str, String)> {
    let Some(raw) = body.get("replyTarget") else {
        return Ok(RoomReplyTarget::Auto);
    };
    if raw.is_null() {
        return Ok(RoomReplyTarget::Auto);
    }
    let Some(obj) = raw.as_object() else {
        return Err((
            "invalid_reply_target",
            "replyTarget must be a JSON object".to_string(),
        ));
    };
    let mode = obj
        .get("mode")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
        .to_ascii_lowercase();
    match mode.as_str() {
        "bot" => {
            let Some(bot_id) = obj
                .get("botId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return Err((
                    "invalid_reply_target",
                    "replyTarget.botId is required when replyTarget.mode is 'bot'".to_string(),
                ));
            };
            Ok(RoomReplyTarget::Bot(bot_id.to_string()))
        }
        "all" => Ok(RoomReplyTarget::All),
        _ => Err((
            "invalid_reply_target",
            "replyTarget.mode must be 'bot' or 'all'".to_string(),
        )),
    }
}

pub(crate) fn delegation_policy_denied(
    ctx: &Batch3Context<'_>,
    canonical_bot_id: &str,
    reason_code: &str,
) -> Response<Full<Bytes>> {
    match reason_code {
        "bot_paused" => crate::policy_shadow::stop_deny_http_response(
            af_protocol::policy::PolicyDenyReason::ScopePaused,
            ctx.csp_host,
            ctx.skip_csp,
        ),
        "bot_archived" => ctx.err(
            StatusCode::CONFLICT,
            "bot_not_active",
            &format!("Bot {canonical_bot_id} is not active ({reason_code})"),
        ),
        "estop_active" => crate::policy_shadow::stop_deny_http_response(
            af_protocol::policy::PolicyDenyReason::EstopActive,
            ctx.csp_host,
            ctx.skip_csp,
        ),
        _ => ctx.err(
            StatusCode::FORBIDDEN,
            "af_delegate_denied",
            &format!("af delegation denied by policy ({reason_code})"),
        ),
    }
}

fn parse_delegation_approval_binding(
    body: &Value,
    actor: &str,
    repo_id: &str,
    raw_task: &str,
) -> Result<Option<AfDelegationApprovalBinding>, &'static str> {
    let Some(raw_approval) = body.get("approvalId") else {
        let stray = ["runId", "stepId", "policyEpoch"]
            .iter()
            .any(|key| body.get(*key).is_some());
        return if stray {
            Err("approvalId is required when runId, stepId or policyEpoch is given")
        } else {
            Ok(None)
        };
    };
    fn text(value: Option<&Value>) -> Option<&str> {
        value
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }
    let Some(approval_id) = text(Some(raw_approval)) else {
        return Err("approvalId must be a non-empty string");
    };
    let (Some(run_id), Some(step_id)) = (text(body.get("runId")), text(body.get("stepId"))) else {
        return Err("approvalId requires runId and stepId");
    };
    let Some(policy_epoch) = body.get("policyEpoch").and_then(Value::as_i64) else {
        return Err("approvalId requires an integer policyEpoch");
    };
    let step_ok = step_id.len() <= 64
        && step_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if !step_ok {
        return Err("stepId must match ^[A-Za-z0-9_-]{1,64}$");
    }
    Ok(Some(AfDelegationApprovalBinding {
        approval_id: approval_id.to_string(),
        actor: if actor.trim().is_empty() {
            "local-human".to_string()
        } else {
            actor.to_string()
        },
        run_id: run_id.to_string(),
        step_id: step_id.to_string(),
        payload_sha256: af_desk_db::af_delegate_payload_sha256(repo_id, raw_task),
        policy_epoch,
        allow_pending_improvement: false,
        expected_head_sha: None,
    }))
}

fn delegation_refusal_response(
    outcome: &AfDelegationOutcome,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let AfDelegationOutcome::FallbackPrefill {
        fallback_reason_code,
        reason,
        ..
    } = outcome
    else {
        return None;
    };
    let status = match *fallback_reason_code {
        "general_project_delegation_forbidden" | "invalid_request" => StatusCode::BAD_REQUEST,
        "project_not_found" | "project_path_unavailable" => StatusCode::NOT_FOUND,
        "outside_code_scope"
        | "scope_paths_required"
        | "mixed_scope_unenforceable"
        | "invalid_project_mode"
        | "path_escape"
        | "report_only"
        | "estop_active" => StatusCode::FORBIDDEN,
        "improvement_requires_execute"
        | "stale_report"
        | "project_paused"
        | "scope_paused"
        | "host_boot_hold" => StatusCode::CONFLICT,
        _ => return None,
    };
    Some(ctx.err(status, fallback_reason_code, reason))
}

fn delegation_outcome_to_http_payload(outcome: AfDelegationOutcome) -> Value {
    match outcome {
        AfDelegationOutcome::Delegated {
            delegation_id,
            request_id,
            af_run_id,
            status,
            project_id,
            project_name,
            project_path: _,
            branch,
            worktree,
            tainted,
            prefill,
        } => json!({
            "ok": true,
            "delegated": true,
            "delegationId": delegation_id,
            "requestId": request_id,
            "afRunId": af_run_id,
            "status": status,
            "projectId": project_id,
            "projectName": project_name,
            "branch": branch,
            "worktree": worktree,
            "taint": i64::from(tainted),
            "tainted": tainted,
            "targetSurface": "af_run",
            "prefill": prefill,
        }),
        AfDelegationOutcome::FallbackPrefill {
            fallback_reason_code,
            reason,
            tainted,
            prefill,
        } => json!({
            "ok": true,
            "delegated": false,
            "reason": reason,
            "fallbackReasonCode": fallback_reason_code,
            "taint": i64::from(tainted),
            "tainted": tainted,
            "requiresHumanConfirmation": true,
            "targetSurface": "session_start",
            "prefill": prefill,
        }),
    }
}

async fn handle_room_delegate_af(
    room_id: &str,
    body: &Value,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    let rid_lookup = room_id.to_string();
    let (room, room_tainted) = match run_db(ctx.db, move |db| {
        let r = db.get_p4_room(&rid_lookup)?;
        let tainted =
            r["taint"].as_i64().unwrap_or(0) != 0 || db.is_p4_room_tainted(&rid_lookup)?;
        Ok((r, tainted))
    })
    .await
    {
        Ok(pair) => pair,
        Err(err) => return db_error_response(err, &b1),
    };
    if room["state"].as_str() == Some("ARCHIVED") {
        return ctx.err(
            StatusCode::CONFLICT,
            "room_archived",
            "Cannot delegate af run from an archived room",
        );
    }
    let raw_task = body
        .get("task")
        .or_else(|| body.get("prompt"))
        .or_else(|| body.get("message"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty());
    let task_raw = raw_task.map(str::trim);
    let Some(task_str) = task_raw else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "task is required for af delegation",
        );
    };

    let members = room_member_ids(&room);

    let requested_bot_id = match body.get("botId") {
        None | Some(Value::Null) => None,
        Some(Value::String(raw)) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return ctx.err(
                    StatusCode::BAD_REQUEST,
                    "invalid_bot_id",
                    "botId must be a non-empty string",
                );
            }
            Some(trimmed.to_string())
        }
        Some(_) => {
            return ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_bot_id",
                "botId must be a non-empty string",
            );
        }
    };

    let resolved_member_id = if let Some(req_bid) = requested_bot_id {
        if !members.iter().any(|m| m == &req_bid) {
            return ctx.err(
                StatusCode::FORBIDDEN,
                "bot_not_room_member",
                &format!("Bot {req_bid} is not an invited member of room {room_id}"),
            );
        }
        req_bid
    } else if let Some(first_member) = members.first() {
        first_member.clone()
    } else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "bot_id_required",
            "Room has no invited member bots for af delegation",
        );
    };

    let requested_project_id = body
        .get("projectId")
        .or_else(|| body.get("project"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let (resolved_project, public_project_id) = if let Some(pid) = requested_project_id {
        match run_db(ctx.db, move |db| {
            let aliases = Registry::aliases(db)?;
            let mut storage_id = pid;
            aliases.storage_id(&mut storage_id);
            let project = db.get_project(&storage_id)?;
            let mut public_id = project.id.clone();
            aliases.public_id(&mut public_id);
            Ok((project, public_id))
        })
        .await
        {
            Ok((project, public_id)) => (Some(project), Some(public_id)),
            Err(err) => return db_error_response(err, &b1),
        }
    } else {
        (None, None)
    };
    let target_paths = match extract_delegation_target_paths(body) {
        Ok(paths) => paths,
        Err(msg) => return ctx.err(StatusCode::BAD_REQUEST, "invalid_request", msg),
    };
    if let Some(ref project) = resolved_project
        && let Err((status, code, msg)) =
            check_project_allows_code_delegation(project, target_paths.as_deref())
    {
        return ctx.err(status, code, &msg);
    }

    let repo_target = resolved_project
        .as_ref()
        .map(|p| p.id.clone())
        .unwrap_or_else(|| format!("room:{room_id}"));
    let bid_for_policy = resolved_member_id.clone();
    let repo_for_policy = repo_target.clone();
    let project_id_for_policy = resolved_project.as_ref().map(|p| p.id.clone());
    let deleg_host_mode = ctx.host_state.current_mode();
    let policy_check = run_db(ctx.db, move |db| {
        let bot = db.get_bot(&bid_for_policy)?;
        let canonical_bot_id = bot["botId"].as_str().unwrap_or(&bid_for_policy).to_string();
        let state = bot["state"].as_str().unwrap_or("active").to_string();
        let bot_paused = crate::policy_shadow::is_bot_scope_paused(db, &canonical_bot_id);
        let project_paused = project_id_for_policy
            .as_deref()
            .is_some_and(|pid| crate::policy_shadow::is_project_scope_paused(db, pid));
        let stop_res = crate::policy_shadow::enforce_stop_policy(
            db,
            deleg_host_mode,
            bot_paused,
            project_paused,
        );
        let decision = db.evaluate_af_delegation_policy(
            &canonical_bot_id,
            &repo_for_policy,
            room_tainted,
            None,
        )?;
        Ok((canonical_bot_id, state, stop_res, decision))
    })
    .await;
    let (canonical_bot_id, bot_state, stop_res, decision) = match policy_check {
        Ok(res) => res,
        Err(err) => return db_error_response(err, &b1),
    };

    if !members.iter().any(|m| m == &canonical_bot_id) {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "bot_not_room_member",
            &format!("Bot {canonical_bot_id} is not an invited member of room {room_id}"),
        );
    }
    if let Err(reason) = stop_res {
        return crate::policy_shadow::stop_deny_http_response(reason, ctx.csp_host, ctx.skip_csp);
    }
    if decision.effect == DecisionEffect::Deny {
        return delegation_policy_denied(ctx, &canonical_bot_id, &decision.reason_code);
    }
    if bot_state != "active" {
        return ctx.err(
            StatusCode::CONFLICT,
            "bot_not_active",
            &format!("Bot {canonical_bot_id} is not active (state={bot_state})"),
        );
    }

    if room_tainted && decision.effect == DecisionEffect::Ask {
        let owner_confirmed = body.get("ownerConfirmed").and_then(Value::as_bool) == Some(true)
            || body.get("confirmedHuman").and_then(Value::as_bool) == Some(true);
        if !owner_confirmed {
            return json_response_opts(
                StatusCode::CONFLICT,
                &json!({
                    "error": {
                        "code": "tainted_room_confirmation_required",
                        "message": "Explicit owner confirmation (ownerConfirmed: true) is required to delegate from a tainted room",
                        "reason": decision.reason_code,
                    },
                    "taint": 1,
                    "tainted": true,
                    "requiresOwnerConfirmation": true,
                    "policyDecision": {
                        "effect": "ask",
                        "reasonCode": decision.reason_code,
                        "effectiveClass": decision.effective_class.as_str(),
                    }
                }),
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
        if !crate::triangulation::is_triangulation_owner_actor(ctx.actor) {
            return ctx.err(
                StatusCode::FORBIDDEN,
                "owner_confirmation_forbidden",
                "Only the room owner may confirm tainted room delegation",
            );
        }
    }

    let approval_binding = match parse_delegation_approval_binding(
        body,
        ctx.actor,
        public_project_id.as_deref().unwrap_or(""),
        raw_task.unwrap_or_default(),
    ) {
        Ok(binding) => binding,
        Err(msg) => return ctx.err(StatusCode::BAD_REQUEST, "invalid_request", msg),
    };
    if decision.effect == DecisionEffect::Ask && approval_binding.is_none() {
        return ctx.err(
            StatusCode::CONFLICT,
            "approval_required",
            "An approved af_delegate approval (approvalId, runId, stepId, policyEpoch) is required",
        );
    }

    let title = body
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(redact_card_artifact_text)
        .unwrap_or_else(|| {
            room["name"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("room-delegation")
                .to_string()
        });
    let slug = safe_artifact_slug(&title, "room-delegation");
    let branch_name = safe_branch_name(body.get("branchName").and_then(Value::as_str), &slug);
    let outcome = start_af_delegation(
        ctx.db,
        ctx.realtime,
        ctx.data_dir,
        AfDelegationParams {
            origin: DelegationOrigin::Room {
                room_id: room_id.to_string(),
                card_id: None,
                bot_id: canonical_bot_id,
            },
            project: resolved_project,
            title,
            task: redact_card_artifact_text(task_str),
            branch_name,
            provider: body
                .get("provider")
                .and_then(Value::as_str)
                .map(ToString::to_string),
            composition: body
                .get("composition")
                .and_then(Value::as_str)
                .map(ToString::to_string),
            model: body
                .get("model")
                .and_then(Value::as_str)
                .map(ToString::to_string),
            effort: body
                .get("effort")
                .and_then(Value::as_str)
                .map(ToString::to_string),
            managed: body
                .get("managed")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            taint: room_tainted,
            approval_binding,
            target_paths,
        },
        ctx.state.subscribe_shutdown(),
    )
    .await;
    if let AfDelegationOutcome::Delegated {
        ref project_path, ..
    } = outcome
    {
        ctx.state.notify_af_start(Some(project_path), None);
    }
    if let Some(refusal) = delegation_refusal_response(&outcome, ctx) {
        return refusal;
    }
    let payload = delegation_outcome_to_http_payload(outcome);
    json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
}

#[derive(Clone)]
pub(super) struct RoomSender {
    owner: bool,
    principal: String,
    scope: String,
}

pub(super) fn room_sender(ctx: &Batch3Context<'_>, room: &str) -> Option<RoomSender> {
    let session = if crate::http_primitives::is_valid_mobile_scope(ctx.actor)
        || ctx.actor == "desktop:attach"
    {
        let verified = ctx.b2.verify_cds_token(ctx.bearer_token?)?;
        if verified.scope != ctx.actor {
            return None;
        }
        Some(verified.session_id)
    } else if ctx.actor == "desktop_owner:local-human"
        || ctx
            .actor
            .strip_prefix("ssh_attach:")
            .is_some_and(|id| !id.is_empty())
    {
        None
    } else {
        return None;
    };
    let binding = serde_json::to_vec(&("room-send-v1", ctx.actor, session, room)).ok()?;
    let principal = af_desk_db::write::sha256_lower_hex(&binding);
    let owner = crate::triangulation::is_triangulation_owner_actor(ctx.actor);
    if owner && !current_room_owner(&ctx.state.bot, room, &principal) {
        return None;
    }
    Some(RoomSender {
        owner,
        principal,
        scope: crate::routes_batch3::channels_ops::hmac_sha256_lower_hex(
            ctx.install_token.as_bytes(),
            &binding,
        ),
    })
}

pub use crate::runtime_state::current_room_owner;

impl RoomSender {
    fn normalize(
        &self,
        body: &mut Value,
    ) -> Result<af_desk_db::rooms::sender::VerifiedPost, af_desk_db::DbError> {
        let invalid = |code| af_desk_db::DbError::InvalidInput {
            code,
            message: "Invalid room sender".into(),
        };
        if !body.is_object() {
            return Err(invalid("invalid_request"));
        }
        let mut claimed = None;
        for field in ["senderBotId", "botId", "authorBotId"] {
            if body[field].is_null() {
                continue;
            }
            let id = body[field]
                .as_str()
                .ok_or_else(|| invalid("invalid_sender_bot_id"))?
                .trim();
            if !id.is_empty() && claimed.replace(id).is_some_and(|prior| prior != id) {
                return Err(invalid("invalid_sender_bot_id"));
            }
        }
        let origin = match &body["originClass"] {
            Value::Null => String::new(),
            Value::String(s) => s.trim().to_ascii_lowercase(),
            _ => return Err(invalid("invalid_origin_class")),
        };
        if !matches!(
            origin.as_str(),
            "" | "owner" | "guest" | "bot" | "external" | "system"
        ) {
            return Err(invalid("invalid_origin_class"));
        }
        for field in ["autoRun", "handoff"] {
            if !body[field].is_null() && !body[field].is_boolean() {
                return Err(invalid("invalid_request"));
            }
        }
        let role = if self.owner { "owner" } else { "guest" };
        let author = if self.owner { "owner" } else { &self.principal };
        let claimed_author = match &body["authorRef"] {
            Value::Null => "",
            Value::String(s) => s.trim(),
            _ => return Err(invalid("invalid_author_ref")),
        };
        let corrected = claimed.is_some()
            || !origin.is_empty() && origin != role
            || !claimed_author.is_empty() && claimed_author != author;
        let verified = af_desk_db::rooms::sender::VerifiedPost {
            principal: self.principal.clone(),
            owner: self.owner,
            corrected,
            queue_only: false,
            resumed: false,
            auto_run: body["autoRun"].as_bool().unwrap_or(true),
            handoff: body["handoff"] == true
                || body["handoffToBotId"]
                    .as_str()
                    .is_some_and(|v| !v.trim().is_empty()),
        };
        let object = body
            .as_object_mut()
            .ok_or_else(|| invalid("invalid_request"))?;
        for field in ["senderBotId", "authorBotId", "botId", "executionHold"] {
            object.remove(field);
        }
        body["originClass"] = json!(role);
        body["authorRef"] = json!(author);
        Ok(verified)
    }

    pub(super) fn enqueue(
        self,
        db: &af_desk_db::DeskDb,
        state: &crate::routes_batch3::Batch3State,
        room: &str,
        mut body: Value,
        flags: &af_desk_db::room_summary::RoomGrantFlags,
    ) -> Result<Value, af_desk_db::DbError> {
        if let Some(scope) = body.get("roomSendScope")
            && scope.as_str() != Some(&self.scope)
        {
            return Err(af_desk_db::DbError::Conflict {
                code: "room_sender_changed",
                message: "Room sender changed".into(),
            });
        }
        let key = af_desk_db::rooms::RoomSendKey::from_request(&self.principal, &mut body)?;
        let mut source = self.normalize(&mut body)?;
        source.queue_only = true;
        body["sendMode"] = json!("queue");
        let sent = db.send_verified_room_request(
            room,
            &body,
            flags,
            key.as_ref(),
            None,
            (&source, &|actor| {
                current_room_owner(&state.bot, room, actor)
            }),
        )?;
        let sent = self.expose(db, room, sent)?;
        Ok(json!({
            "ok":true, "queueItem":sent["queueItem"], "queue":db.list_p4_room_queue(room)?,
            "room":sent, "message":sent["message"], "duplicate":sent["duplicate"]
        }))
    }

    fn expose(
        &self,
        db: &af_desk_db::DeskDb,
        room: &str,
        mut value: Value,
    ) -> Result<Value, af_desk_db::DbError> {
        if self.owner {
            db.attach_room_holds(room, &self.principal, &mut value)?;
        }
        Ok(value)
    }
}

fn room_send_error_response(
    err: af_desk_db::DbError,
    ctx: &Batch3Context<'_>,
    b1: &crate::batch1_context::Batch1Context<'_>,
) -> Response<Full<Bytes>> {
    match err {
        af_desk_db::DbError::Conflict { code, message }
            if code == crate::providers::CAPABILITY_UNAVAILABLE_CODE =>
        {
            crate::providers::agy_read_only_unavailable_response_with_message(
                Some(ctx.data_dir),
                &message,
                ctx.csp_host,
                ctx.skip_csp,
            )
        }
        af_desk_db::DbError::Conflict { code, message }
            if matches!(
                code,
                "room_queue_launch_uncertain" | "room_queue_launch_reserved"
            ) =>
        {
            let launch_state = if code == "room_queue_launch_uncertain" {
                "unknown"
            } else {
                "reserved"
            };
            json_response_opts(
                StatusCode::CONFLICT,
                &json!({
                    "error": {
                        "code": code,
                        "message": message,
                        "state": launch_state,
                    },
                    "state": launch_state,
                    "launchState": launch_state,
                }),
                ctx.csp_host,
                ctx.skip_csp,
            )
        }
        other => db_error_response(other, b1),
    }
}

fn delivery_changed() -> af_desk_db::DbError {
    af_desk_db::DbError::Conflict {
        code: "room_delivery_changed",
        message: "Check the original delivery again".to_owned(),
    }
}

async fn room_delivery_action(
    ctx: &Batch3Context<'_>,
    room_id: String,
    body: Value,
    resume: bool,
) -> Response<Full<Bytes>> {
    use af_desk_db::room_summary::RoomDelivery;
    let Some(sender) = room_sender(ctx, &room_id) else {
        return ctx.err(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "Room sender session expired",
        );
    };
    if body["roomSendScope"].as_str() != Some(&sender.scope) {
        return ctx.err(
            StatusCode::CONFLICT,
            "room_sender_changed",
            "Room sender changed",
        );
    }
    let Some(id) = body["clientMessageId"]
        .as_str()
        .filter(|s| !s.trim().is_empty() && s.len() <= 256)
        .map(str::to_owned)
    else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_client_message_id",
            "Invalid clientMessageId",
        );
    };
    let token = body["resumeToken"].as_str().map(str::to_owned);
    if resume != token.is_some()
        || body
            .as_object()
            .is_none_or(|o| o.len() != if resume { 3 } else { 2 })
    {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_room_delivery",
            "Invalid delivery query",
        );
    }
    let runtime = room_runner_runtime(ctx);
    let owner_initiated = crate::triangulation::is_triangulation_owner_actor(ctx.actor);
    let grant = crate::policy_shadow::elevation_grant_for_actor(ctx.actor);
    let key = ctx.install_token.as_bytes().to_vec();
    let db = Arc::clone(ctx.db);
    let realtime = Arc::clone(ctx.realtime);
    let result = tokio::spawn(async move {
        let result = run_db(&db, move |db| {
            let _guard = if resume {
                Some(
                    runtime
                        .state
                        .room_lock(&room_id)
                        .try_lock_owned()
                        .map_err(|_| delivery_changed())?,
                )
            } else {
                None
            };
            use af_desk_db::rooms::sender::{HeldAction, HeldActionRequest};
            let current =
                || sender.owner && current_room_owner(&runtime.state, &room_id, &sender.principal);
            if !current() {
                if resume {
                    return Err(delivery_changed());
                }
                return Ok(json!({"status":"unknown"}));
            }
            let permitted = crate::policy_shadow::enforce_stop_policy(
                db,
                runtime.state.current_host_mode(),
                false,
                false,
            )
            .is_ok();
            let lookup = |proof: Option<&str>| {
                db.held_action(
                    HeldActionRequest {
                        room_id: &room_id,
                        principal: &sender.principal,
                        client_id: &id,
                        token: proof,
                    },
                    |bytes| crate::routes_batch3::channels_ops::hmac_sha256_lower_hex(&key, bytes),
                    |actor| permitted && current_room_owner(&runtime.state, &room_id, actor),
                    || has_active_room_run(&runtime.state, &room_id),
                )
            };
            let mut held = lookup(None)?;
            if let HeldAction::Ready(signature, run) = &held {
                let reply = crate::room_runner::parse_persisted_reply_target(Some(&run.reply));
                ensure_room_provider_support(
                    db,
                    &db.get_p4_room(&room_id)?,
                    Some(&room_id),
                    crate::room_runner::RoomOpening {
                        reply: &reply,
                        explicit: Some(&run.target),
                        content: &run.content,
                        deep_drill: run.deep_drill,
                        grant,
                    },
                )?;
                if let Some(proof) = token.as_deref() {
                    if proof != signature {
                        return Err(delivery_changed());
                    }
                    held = lookup(Some(proof))?;
                }
            }
            match held {
                HeldAction::Missing => {}
                HeldAction::Start(run) => {
                    spawn_room_run(
                        runtime,
                        RoomRunRequest {
                            room_id,
                            chain_id: Some(run.chain_id),
                            trigger_message_id: Some(run.message_id),
                            trigger_content: run.content,
                            explicit_target_bot_id: Some(run.target),
                            reply_target: crate::room_runner::parse_persisted_reply_target(Some(
                                &run.reply,
                            )),
                            deep_drill: run.deep_drill,
                            improvement_phase: None,
                            owner_initiated,
                            elevation_grant: grant,
                            initiator_kind: af_desk_db::UsageInitiatorKind::from_grant(grant),
                        },
                    );
                    return Ok(json!({"status":"accepted"}));
                }
                _ if resume => return Err(delivery_changed()),
                HeldAction::Ready(signature, _) => {
                    return Ok(json!({"status":"resumable","resumeToken":signature}));
                }
                HeldAction::Reserved => return Ok(json!({"status":"reserved"})),
                HeldAction::Blocked => return Ok(json!({"status":"unknown"})),
            }
            let authorized = |actor: &str| current_room_owner(&runtime.state, &room_id, actor);
            let state = db.room_delivery(&room_id, &sender.principal, &id, authorized)?;
            let candidate = match state {
                RoomDelivery::Candidate(c) => c,
                _ if resume => return Err(delivery_changed()),
                RoomDelivery::Unknown => return Ok(json!({"status":"unknown"})),
                RoomDelivery::Reserved => return Ok(json!({"status":"reserved"})),
                RoomDelivery::Accepted => return Ok(json!({"status":"accepted"})),
            };
            let rec = &candidate.record;
            let evidence = crate::room_runner::read_room_queue_launch_receipt(
                &runtime.data_dir,
                &room_id,
                &rec.request_id,
            )
            .filter(|r| {
                r.room_id == room_id
                    && r.queue_id == rec.queue_id
                    && r.request_id == rec.request_id
                    && r.bot_id == rec.bot_id
                    && r.chain_id == rec.chain_id
                    && r.turn_seq == rec.turn_seq
            });
            let outcome = evidence.as_ref().map(|r| r.outcome.as_str());
            let not_executed = match outcome {
                Some("not_executed") => true,
                None => candidate.confirmed_not_executed,
                _ => false,
            };
            if !not_executed || has_active_room_run(&runtime.state, &room_id) {
                if resume {
                    return Err(delivery_changed());
                }
                let status = if outcome == Some("accepted") {
                    "accepted"
                } else if rec.state == af_desk_db::room_summary::QueueLaunchState::Reserved {
                    "reserved"
                } else {
                    "unknown"
                };
                return Ok(json!({"status":status}));
            }
            if crate::policy_shadow::room_queue_grant_db(db, &room_id, &rec.queue_id, true) != grant
                || crate::policy_shadow::enforce_stop_policy(
                    db,
                    runtime.state.current_host_mode(),
                    false,
                    false,
                )
                .is_err()
            {
                if resume {
                    return Err(delivery_changed());
                }
                return Ok(json!({"status":"unknown"}));
            }
            let signature = crate::routes_batch3::channels_ops::hmac_sha256_lower_hex(
                &key,
                &serde_json::to_vec(&(
                    "room-resume-v1",
                    &sender.scope,
                    &id,
                    &candidate,
                    &evidence,
                ))?,
            );
            if !resume {
                return Ok(json!({"status":"resumable","resumeToken":signature}));
            }
            if token.as_deref() != Some(&signature) {
                return Err(delivery_changed());
            }
            let item = &candidate.item;
            let reply = crate::room_runner::parse_persisted_reply_target(item.get("replyTarget"));
            let content = item["content"]
                .as_str()
                .ok_or_else(delivery_changed)?
                .to_owned();
            let deep_drill = item["deepDrill"].as_bool().unwrap_or(false);
            let explicit = item["targetBotId"].as_str().map(str::to_owned);
            ensure_room_provider_support(
                db,
                &db.get_p4_room(&room_id)?,
                Some(&room_id),
                crate::room_runner::RoomOpening {
                    reply: &reply,
                    explicit: explicit.as_deref(),
                    content: &content,
                    deep_drill,
                    grant,
                },
            )?;
            let claim =
                db.resume_delivery(&room_id, &sender.principal, &id, &candidate, authorized)?;
            let resume_improvement_phase =
                crate::providers::improvement_scope::parse_requested_improvement_phase(item);
            crate::room_runner::spawn_room_run_with_queue(
                runtime,
                RoomRunRequest {
                    room_id,
                    chain_id: Some(claim.chain_id),
                    trigger_message_id: Some(claim.queue_id),
                    trigger_content: content,
                    explicit_target_bot_id: explicit,
                    reply_target: reply,
                    deep_drill,
                    improvement_phase: resume_improvement_phase,
                    owner_initiated,
                    elevation_grant: grant,
                    initiator_kind: af_desk_db::UsageInitiatorKind::from_grant(grant),
                },
                Some(claim.turn_seq),
            );
            Ok(json!({"status":"accepted"}))
        })
        .await;
        if resume {
            sync_db_events_and_notify(&db, &realtime).await
        }
        result
    })
    .await
    .unwrap_or_else(|e| Err(af_desk_db::DbError::Io(std::io::Error::other(e))));
    match result {
        Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
        Err(err) => room_send_error_response(err, ctx, &ctx.as_batch1()),
    }
}

fn trimmed_str(value: Option<&Value>) -> Option<&str> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

async fn verify_room_material(
    ctx: &Batch3Context<'_>,
    room_id: &str,
    body: &Value,
) -> Result<Option<crate::project_materials::VerifiedMaterial>, Box<Response<Full<Bytes>>>> {
    let reply_target = body
        .get("replyTarget")
        .and_then(Value::as_object)
        .filter(|target| target.get("mode").and_then(Value::as_str) == Some("bot"))
        .and_then(|target| target.get("botId"));
    let explicit_target = body
        .get("handoffToBotId")
        .or_else(|| body.get("toBotId"))
        .or_else(|| body.get("targetBotId"));
    crate::project_materials::verify_material_ref_for_send(
        &ctx.as_material_guard(),
        body,
        crate::project_materials::MaterialSendTarget::RoomMessage {
            room_id,
            reply_target_bot_id: trimmed_str(reply_target),
            explicit_target_bot_id: trimmed_str(explicit_target),
            deep_drill: body
                .get("deepDrill")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            body_project_id: trimmed_str(body.get("projectId")),
        },
    )
    .await
}

pub(super) async fn accept_room_material(
    ctx: &Batch3Context<'_>,
    room_id: &str,
    body: &mut Value,
) -> Result<(), Box<Response<Full<Bytes>>>> {
    match verify_room_material(ctx, room_id, body).await? {
        Some(verified) => verified
            .apply(body)
            .map_err(|err| Box::new(db_error_response(err, &ctx.as_batch1()))),
        None => Ok(()),
    }
}

async fn handle_rooms_route(
    method: &Method,
    sub: &str,
    ctx: &Batch3Context<'_>,
    q: &BTreeMap<String, String>,
) -> Option<Response<Full<Bytes>>> {
    let b1 = ctx.as_batch1();
    if sub == "/rooms" {
        return match *method {
            Method::GET => {
                let bot_filter = q.get("botId").filter(|s| !s.is_empty()).cloned();
                let include_archived = q
                    .get("includeArchived")
                    .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
                let scope = crate::routes_batch3::request_read_scope(ctx);
                let res = run_db(ctx.db, move |db| {
                    let mut rooms =
                        db.list_p4_rooms_filtered(bot_filter.as_deref(), include_archived)?;
                    if scope.is_restricted() {
                        let aliases = crate::features::read_api::registry::Registry::aliases(db)?;
                        rooms.retain(|room| {
                            room.get("roomId")
                                .and_then(Value::as_str)
                                .is_some_and(|rid| {
                                    crate::mobile_project_scope::room_in_scope(
                                        db, &aliases, &scope, rid,
                                    )
                                    .unwrap_or(false)
                                })
                        });
                    }
                    Ok(rooms)
                })
                .await;
                Some(match res {
                    Ok(mut rooms) => {
                        for room in &mut rooms {
                            attach_room_workspace_fields(room, ctx.data_dir);
                        }
                        json_response_opts(
                            StatusCode::OK,
                            &json!({ "rooms": rooms, "items": rooms }),
                            ctx.csp_host,
                            ctx.skip_csp,
                        )
                    }
                    Err(err) => db_error_response(err, &b1),
                })
            }
            Method::POST => {
                let mut body = match ctx.parse_json_or_empty() {
                    Ok(v) => v,
                    Err(r) => return Some(*r),
                };
                let assigned_room_id = if let Some(obj) = body.as_object_mut() {
                    let room_id = obj
                        .get("roomId")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToString::to_string)
                        .unwrap_or_else(|| format!("room_{}", af_desk_db::write::new_uuid()));
                    obj.insert("roomId".to_string(), json!(room_id.as_str()));
                    Some(room_id)
                } else {
                    None
                };
                let starter_prompt = body
                    .get("starterPrompt")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
                let auto_run = body.get("autoRun").and_then(Value::as_bool).unwrap_or(true);
                let create_deep_drill = body
                    .get("deepDrill")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let create_improvement_phase =
                    crate::providers::improvement_scope::parse_requested_improvement_phase(&body);
                let has_starter = starter_prompt.is_some();
                let grant = crate::policy_shadow::elevation_grant_for_actor(ctx.actor);
                let res = run_db(ctx.db, move |db| {
                    if auto_run && has_starter {
                        ensure_room_provider_support(
                            db,
                            &body,
                            assigned_room_id.as_deref(),
                            crate::room_runner::RoomOpening {
                                reply: &RoomReplyTarget::Auto,
                                explicit: None,
                                content: body["starterPrompt"].as_str().unwrap_or_default().trim(),
                                deep_drill: create_deep_drill,
                                grant,
                            },
                        )?;
                    }
                    db.create_or_upsert_p4_room(&body)
                })
                .await;
                Some(match res {
                    Ok(mut v) => {
                        attach_room_workspace_fields(&mut v, ctx.data_dir);
                        sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                        if auto_run
                            && let Some(prompt_text) = starter_prompt
                            && v["members"].as_array().is_some_and(|m| !m.is_empty())
                            && let Some(room_id) = v["roomId"].as_str()
                        {
                            let trigger_message_id = v["messages"]
                                .as_array()
                                .and_then(|arr| arr.last())
                                .and_then(|m| m["messageId"].as_str())
                                .map(ToString::to_string);
                            spawn_room_run(
                                room_runner_runtime(ctx),
                                RoomRunRequest {
                                    room_id: room_id.to_string(),
                                    chain_id: v["activeChainId"].as_str().map(ToString::to_string),
                                    trigger_message_id,
                                    trigger_content: prompt_text,
                                    explicit_target_bot_id: None,
                                    reply_target: RoomReplyTarget::Auto,
                                    deep_drill: create_deep_drill,
                                    improvement_phase: create_improvement_phase,
                                    owner_initiated:
                                        crate::triangulation::is_triangulation_owner_actor(
                                            ctx.actor,
                                        ),
                                    elevation_grant: grant,
                                    initiator_kind: af_desk_db::UsageInitiatorKind::from_grant(
                                        grant,
                                    ),
                                },
                            );
                        }
                        json_response_opts(StatusCode::CREATED, &v, ctx.csp_host, ctx.skip_csp)
                    }
                    Err(af_desk_db::DbError::Conflict { code, message })
                        if code == crate::providers::CAPABILITY_UNAVAILABLE_CODE =>
                    {
                        crate::providers::agy_read_only_unavailable_response_with_message(
                            Some(ctx.data_dir),
                            &message,
                            ctx.csp_host,
                            ctx.skip_csp,
                        )
                    }
                    Err(err) => db_error_response(err, &b1),
                })
            }
            _ => None,
        };
    }

    if let Some(resp) = crate::routes_batch3::room_summary::handle(method, sub, ctx).await {
        return Some(resp);
    }

    let rest = sub.strip_prefix("/rooms/")?;
    if *method == Method::GET
        && let Some((room, chain)) = rest
            .strip_suffix("/reply-progress")
            .and_then(|path| path.split_once("/chains/"))
    {
        let missing = || {
            ctx.err(
                StatusCode::NOT_FOUND,
                "room_chain_not_found",
                "Room chain not found",
            )
        };
        if room.is_empty()
            || chain.is_empty()
            || room.contains('/')
            || chain.contains('/')
            || room_sender(ctx, room).is_none()
        {
            return Some(missing());
        }
        let room = room.to_owned();
        let chain = chain.to_owned();
        return Some(
            match run_db(ctx.db, move |db| db.room_reply_progress(&room, &chain)).await {
                Ok(Some(value)) => {
                    json_response_opts(StatusCode::OK, &value, ctx.csp_host, ctx.skip_csp)
                }
                Ok(None) => missing(),
                Err(err) => db_error_response(err, &b1),
            },
        );
    }
    if !rest.contains('/') {
        let rid = rest.to_string();
        return match *method {
            Method::GET => {
                let data_dir = ctx.data_dir.to_path_buf();
                let reader = room_sender(ctx, &rid);
                let res = run_db(ctx.db, move |db| {
                    let (_, reconciled) = crate::room_runner::reconcile_room_unknown_queue_launches(
                        db, &data_dir, &rid,
                    );
                    let room = db.room_detail(&rid, reader.is_some())?;
                    let room = match reader {
                        Some(s) => s.expose(db, &rid, room)?,
                        None => room,
                    };
                    Ok((room, reconciled))
                })
                .await;
                Some(match res {
                    Ok((mut v, reconciled)) => {
                        if reconciled {
                            sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                        }
                        if let Some(sender) = room_sender(ctx, rest) {
                            v["roomSendScope"] = Value::String(sender.scope);
                        }
                        attach_room_workspace_fields(&mut v, ctx.data_dir);
                        json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp)
                    }
                    Err(err) => db_error_response(err, &b1),
                })
            }
            Method::PATCH => {
                let body = match ctx.parse_json_or_empty() {
                    Ok(v) => v,
                    Err(r) => return Some(*r),
                };
                let res = run_db(ctx.db, move |db| db.update_p4_room(&rid, &body)).await;
                Some(match res {
                    Ok(mut v) => {
                        attach_room_workspace_fields(&mut v, ctx.data_dir);
                        sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                        json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp)
                    }
                    Err(err) => db_error_response(err, &b1),
                })
            }
            Method::DELETE => {
                cancel_active_room_run(&ctx.state.bot, &rid);
                let rid_db = rid.clone();
                let res = run_db(ctx.db, move |db| {
                    db.delete_p4_room(&rid_db)?;
                    crate::policy_shadow::clear_room_turn_grants_db(db, &rid_db);
                    Ok(())
                })
                .await;
                Some(match res {
                    Ok(()) => {
                        sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                        json_response_opts(
                            StatusCode::OK,
                            &json!({ "ok": true, "roomId": rid, "purgeQueued": true }),
                            ctx.csp_host,
                            ctx.skip_csp,
                        )
                    }
                    Err(err) => db_error_response(err, &b1),
                })
            }
            _ => None,
        };
    }

    let (rid, action) = rest.split_once('/')?;
    if rid.is_empty() {
        return None;
    }
    if action == "messages" && *method == Method::GET {
        let before_seq = match q
            .get("beforeSeq")
            .map(String::as_str)
            .filter(|s| !s.is_empty())
        {
            Some(raw) => match parse_decimal_cursor(raw) {
                Ok(val) => Some(val),
                Err(err) => return Some(db_error_response(err, &b1)),
            },
            None => None,
        };
        let limit = match parse_history_page_limit(q.get("limit").map(String::as_str)) {
            Ok(val) => val,
            Err(err) => return Some(db_error_response(err, &b1)),
        };
        let rid_page = rid.to_string();
        let reader = room_sender(ctx, &rid_page);
        let res = run_db(ctx.db, move |db| {
            let page = db.list_p4_room_messages_page(&rid_page, before_seq, limit)?;
            match reader {
                Some(s) => s.expose(db, &rid_page, page),
                None => Ok(page),
            }
        })
        .await;
        return Some(match res {
            Ok(page) => json_response_opts(StatusCode::OK, &page, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, &b1),
        });
    }
    if *method != Method::POST {
        return None;
    }
    if let Some(cards_rest) = action.strip_prefix("cards/") {
        let (card_id, card_action) = cards_rest.split_once('/')?;
        if card_id.is_empty() {
            return None;
        }
        return match card_action {
            "commit" => Some(handle_room_card_commit(rid, card_id, ctx).await),
            "triangulate" => Some(
                crate::triangulation::handle_room_card_triangulate(
                    rid,
                    card_id,
                    &ctx.as_triangulation(),
                )
                .await,
            ),
            _ => None,
        };
    }
    if action.contains('/') {
        return None;
    }
    let body = match ctx.parse_json_or_empty() {
        Ok(v) => v,
        Err(r) => return Some(*r),
    };
    let room_id = rid.to_string();
    if matches!(action, "delivery-status" | "resume-delivery") {
        return Some(room_delivery_action(ctx, room_id, body, action == "resume-delivery").await);
    }
    match action {
        "messages" => {
            if let Some(resp) = crate::conversation_recall::maybe_reject_room_quote_promotion(
                ctx.db,
                ctx.actor,
                &room_id,
                &body,
                ctx.csp_host,
                ctx.skip_csp,
            )
            .await
            {
                return Some(resp);
            }
            let mut body = body;
            let Some(sender) = room_sender(ctx, &room_id) else {
                return Some(ctx.err(
                    StatusCode::UNAUTHORIZED,
                    "unauthorized",
                    "Room sender session expired",
                ));
            };
            if let Some(scope) = body.get("roomSendScope")
                && scope.as_str() != Some(&sender.scope)
            {
                return Some(ctx.err(
                    StatusCode::CONFLICT,
                    "room_sender_changed",
                    "Room sender changed",
                ));
            }
            let verified_material = match verify_room_material(ctx, &room_id, &body).await {
                Ok(verified) => verified,
                Err(resp) => return Some(*resp),
            };
            let key =
                match af_desk_db::rooms::RoomSendKey::from_request(&sender.principal, &mut body) {
                    Ok(key) => key,
                    Err(err) => return Some(db_error_response(err, &b1)),
                };
            if let Some(verified) = verified_material
                && let Err(err) = verified.apply(&mut body)
            {
                return Some(db_error_response(err, &b1));
            }
            let should_spawn = sender.owner && is_owner_room_message(&body);
            let source = match sender.normalize(&mut body) {
                Ok(source) => source,
                Err(err) => return Some(db_error_response(err, &b1)),
            };
            let should_spawn = should_spawn && source.may_start();
            let key = if let Some(key) = key {
                let reader = sender.clone();
                let rid = room_id.clone();
                match run_db(ctx.db, move |db| {
                    Ok((
                        db.replay_room_send(&rid, &key)?
                            .map(|sent| reader.expose(db, &rid, sent))
                            .transpose()?,
                        key,
                    ))
                })
                .await
                {
                    Ok((Some(sent), _)) => {
                        sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                        return Some(json_response_opts(
                            StatusCode::OK,
                            &sent,
                            ctx.csp_host,
                            ctx.skip_csp,
                        ));
                    }
                    Ok((None, key)) => Some(key),
                    Err(err) => return Some(room_send_error_response(err, ctx, &b1)),
                }
            } else {
                None
            };
            let reply_target = match parse_room_reply_target(&body) {
                Ok(target) => target,
                Err((code, msg)) => return Some(ctx.err(StatusCode::BAD_REQUEST, code, &msg)),
            };
            if let RoomReplyTarget::Bot(ref target_bot_id) = reply_target {
                let rid_check = room_id.clone();
                let bid_check = target_bot_id.clone();
                let valid = run_db(ctx.db, move |db| {
                    let snap = db.load_p4_room_execution_snapshot(&rid_check)?;
                    if !snap.members.iter().any(|m| m == &bid_check) {
                        return Ok(false);
                    }
                    Ok(db
                        .get_bot(&bid_check)
                        .ok()
                        .is_some_and(|b| b["state"].as_str() == Some("active")))
                })
                .await;
                match valid {
                    Ok(true) => {}
                    Ok(false) => {
                        return Some(ctx.err(
                            StatusCode::BAD_REQUEST,
                            "invalid_reply_target",
                            "지정한 봇이 이 그룹방의 활성 멤버가 아닙니다.",
                        ));
                    }
                    Err(err) => return Some(db_error_response(err, &b1)),
                }
            }
            let raw_body = body;
            let data_dir_for_att = ctx.data_dir.to_path_buf();
            let rid_for_att = room_id.clone();
            let ingest_res = tokio::task::spawn_blocking(move || {
                prepare_room_uploads(&data_dir_for_att, &rid_for_att, &raw_body)
            })
            .await;
            let (mut body, mut pending) = match ingest_res {
                Ok(Ok(pair)) => pair,
                Ok(Err(err)) => return Some(ctx.err(err.status, err.code, &err.message)),
                Err(err) => {
                    return Some(ctx.err(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "internal_error",
                        &err.to_string(),
                    ));
                }
            };
            if let Some(summary) = format_attachments_summary(pending.files())
                && let Some(obj) = body.as_object_mut()
            {
                let existing = obj
                    .get("content")
                    .or_else(|| obj.get("bodyText"))
                    .or_else(|| obj.get("message"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let combined = if existing.is_empty() {
                    summary
                } else {
                    format!("{existing}\n\n{summary}")
                };
                obj.insert("content".to_string(), Value::String(combined));
            }

            let is_stop_and_send = body.get("sendMode").and_then(Value::as_str).map(str::trim)
                == Some("stop_and_send");
            let explicit_target = body
                .get("handoffToBotId")
                .or_else(|| body.get("toBotId"))
                .or_else(|| body.get("targetBotId"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            let room_deep_drill = body
                .get("deepDrill")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let room_improvement_phase =
                crate::providers::improvement_scope::parse_requested_improvement_phase(&body);
            let rid_for_db = room_id.clone();
            let explicit_for_check = explicit_target.clone();
            let reply_for_check = reply_target.clone();
            let room_msg_grant = crate::policy_shadow::elevation_grant_for_actor(ctx.actor);
            let runtime = room_runner_runtime(ctx);
            let owner_initiated = crate::triangulation::is_triangulation_owner_actor(ctx.actor);
            let persist = move |db: &af_desk_db::DeskDb| {
                if let Some(key) = &key
                    && let Some(sent) = db.replay_room_send(&rid_for_db, key)?
                {
                    return sender.expose(db, &rid_for_db, sent);
                }
                if should_spawn {
                    let room = db.get_p4_room(&rid_for_db)?;
                    let content = ["content", "body", "bodyText", "text"]
                        .iter()
                        .find_map(|key| body.get(key))
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .trim();
                    ensure_room_provider_support(
                        db,
                        &room,
                        Some(&rid_for_db),
                        crate::room_runner::RoomOpening {
                            reply: &reply_for_check,
                            explicit: explicit_for_check.as_deref(),
                            content,
                            deep_drill: room_deep_drill,
                            grant: room_msg_grant,
                        },
                    )?;
                }
                let flags =
                    crate::policy_shadow::room_turn_grant_flags(&rid_for_db, room_msg_grant);
                let current = |actor: &str| current_room_owner(&runtime.state, &rid_for_db, actor);
                let v = if pending.has_uploads() {
                    db.send_verified_room_request(
                        &rid_for_db,
                        &body,
                        &flags,
                        key.as_ref(),
                        Some(&mut |tx| pending.publish_room(tx, &rid_for_db)),
                        (&source, &current),
                    )?
                } else {
                    db.send_verified_room_request(
                        &rid_for_db,
                        &body,
                        &flags,
                        key.as_ref(),
                        None,
                        (&source, &current),
                    )?
                };
                let v = sender.expose(db, &rid_for_db, v)?;
                if v["duplicate"] == true {
                    return Ok(v);
                }
                pending.finish();
                if should_spawn {
                    let queued_only = v["queued"].as_bool() == Some(true);
                    let steered_in_flight = v["steered"].as_bool() == Some(true)
                        && has_active_room_run(&runtime.state, &room_id);
                    let has_members = v["members"].as_array().is_some_and(|m| !m.is_empty());
                    if !queued_only && !steered_in_flight && has_members {
                        let trigger_content = v["message"]["content"]
                            .as_str()
                            .unwrap_or_default()
                            .to_string();
                        let trigger_message_id =
                            v["message"]["messageId"].as_str().map(ToString::to_string);
                        let chain_id = v["activeChainId"].as_str().map(ToString::to_string);
                        spawn_room_run(
                            runtime,
                            RoomRunRequest {
                                room_id,
                                chain_id,
                                trigger_message_id,
                                trigger_content,
                                explicit_target_bot_id: explicit_target,
                                reply_target,
                                deep_drill: room_deep_drill,
                                improvement_phase: room_improvement_phase,
                                owner_initiated,
                                elevation_grant: room_msg_grant,
                                initiator_kind: af_desk_db::UsageInitiatorKind::from_grant(
                                    room_msg_grant,
                                ),
                            },
                        );
                    } else if is_stop_and_send && !has_members {
                        cancel_active_room_run(&runtime.state, &room_id);
                    }
                }
                Ok(v)
            };
            let db = Arc::clone(ctx.db);
            let realtime = Arc::clone(ctx.realtime);
            let res = tokio::spawn(async move {
                let sent = run_db(&db, persist).await?;
                sync_db_events_and_notify(&db, &realtime).await;
                Ok(sent)
            })
            .await
            .unwrap_or_else(|err| Err(af_desk_db::DbError::Io(std::io::Error::other(err))));
            Some(match res {
                Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
                Err(err) => room_send_error_response(err, ctx, &b1),
            })
        }
        "advance" => {
            if has_non_empty_advance_content(&body) {
                let res = run_db(ctx.db, move |db| db.advance_p4_room(&room_id, &body)).await;
                return Some(match res {
                    Ok(v) => {
                        sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                        json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp)
                    }
                    Err(err) => db_error_response(err, &b1),
                });
            }
            let explicit_target = body
                .get("handoffToBotId")
                .or_else(|| body.get("toBotId"))
                .or_else(|| body.get("targetBotId"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            let rid_check = room_id.clone();
            let body_check = body.clone();
            let advance_improvement_phase =
                crate::providers::improvement_scope::parse_requested_improvement_phase(&body);
            let explicit_for_adv = explicit_target.clone();
            let grant = crate::policy_shadow::elevation_grant_for_actor(ctx.actor);
            let check = run_db(ctx.db, move |db| {
                let snap = db.load_p4_room_execution_snapshot(&rid_check)?;
                if let Some(expected) = body_check
                    .get("turnSeq")
                    .or_else(|| body_check.get("expectedTurnSeq"))
                    .and_then(Value::as_i64)
                    && expected != snap.turn_seq
                {
                    return Err(af_desk_db::DbError::Conflict {
                        code: "turn_seq_conflict",
                        message: format!(
                            "Room turnSeq conflict: expected {expected}, current {}",
                            snap.turn_seq
                        ),
                    });
                }
                if matches!(
                    snap.state.as_str(),
                    "HALTED_LOOP" | "HALTED_BUDGET" | "ESTOPPED" | "COMPLETED" | "ARCHIVED"
                ) {
                    return Err(af_desk_db::DbError::Conflict {
                        code: "room_not_active",
                        message: format!(
                            "Room cannot advance or accept turns in state '{}'",
                            snap.state
                        ),
                    });
                }
                let has_registered_bot = snap.members.iter().any(|mid| {
                    db.get_bot(mid)
                        .ok()
                        .is_some_and(|b| b["state"].as_str() == Some("active"))
                });
                if has_registered_bot {
                    let room_val = db.get_p4_room(&rid_check)?;
                    let last_user = snap.messages.iter().rev().find(|m| {
                        m["senderRole"].as_str() == Some("user")
                            && !m.get("turnSeq").is_some_and(Value::is_null)
                    });
                    let content = last_user
                        .and_then(|m| m["content"].as_str())
                        .unwrap_or("Continue the group room discussion.")
                        .to_owned();
                    let message_id = last_user
                        .and_then(|m| m["messageId"].as_str())
                        .map(str::to_owned);
                    ensure_room_provider_support(
                        db,
                        &room_val,
                        Some(&rid_check),
                        crate::room_runner::RoomOpening {
                            reply: &RoomReplyTarget::Auto,
                            explicit: explicit_for_adv.as_deref(),
                            content: &content,
                            deep_drill: false,
                            grant,
                        },
                    )?;
                    Ok(Some((snap.active_chain_id, room_val, content, message_id)))
                } else {
                    Ok(None)
                }
            })
            .await;

            match check {
                Ok(Some((chain_id, room_val, trigger_content, trigger_message_id))) => {
                    spawn_room_run(
                        room_runner_runtime(ctx),
                        RoomRunRequest {
                            room_id,
                            chain_id,
                            trigger_message_id,
                            trigger_content,
                            explicit_target_bot_id: explicit_target,
                            reply_target: RoomReplyTarget::Auto,
                            deep_drill: false,
                            improvement_phase: advance_improvement_phase,
                            owner_initiated: crate::triangulation::is_triangulation_owner_actor(
                                ctx.actor,
                            ),
                            elevation_grant: grant,
                            initiator_kind: af_desk_db::UsageInitiatorKind::from_grant(grant),
                        },
                    );
                    Some(json_response_opts(
                        StatusCode::OK,
                        &room_val,
                        ctx.csp_host,
                        ctx.skip_csp,
                    ))
                }
                Ok(None) => {
                    let res = run_db(ctx.db, move |db| db.advance_p4_room(&room_id, &body)).await;
                    Some(match res {
                        Ok(v) => {
                            sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                            json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp)
                        }
                        Err(err) => db_error_response(err, &b1),
                    })
                }
                Err(af_desk_db::DbError::Conflict { code, message })
                    if code == crate::providers::CAPABILITY_UNAVAILABLE_CODE =>
                {
                    Some(
                        crate::providers::agy_read_only_unavailable_response_with_message(
                            Some(ctx.data_dir),
                            &message,
                            ctx.csp_host,
                            ctx.skip_csp,
                        ),
                    )
                }
                Err(err) => Some(db_error_response(err, &b1)),
            }
        }
        "halt" | "stop" => {
            let state = Arc::clone(ctx.state);
            let res = run_db(ctx.db, move |db| {
                halt_active_room_run(db, &state.bot, &room_id, &body)
            })
            .await;
            Some(match res {
                Ok(v) => {
                    sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                    json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => db_error_response(err, &b1),
            })
        }
        "delegate-af" => Some(handle_room_delegate_af(&room_id, &body, ctx).await),
        "archive" => {
            cancel_active_room_run(&ctx.state.bot, &room_id);
            let res = run_db(ctx.db, move |db| {
                let archived = db.archive_p4_room(&room_id, &body)?;
                crate::policy_shadow::clear_room_turn_grants_db(db, &room_id);
                Ok(archived)
            })
            .await;
            Some(match res {
                Ok(v) => {
                    sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                    json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => db_error_response(err, &b1),
            })
        }
        _ => None,
    }
}

fn redact_card_artifact_text(text: &str) -> String {
    if inspect_chat_markdown_for_persistence(text) == SecretVerdict::Clean {
        return text.to_string();
    }
    let redacted = redact_sensitive_text_untruncated(text);
    if inspect_chat_markdown_for_persistence(&redacted) == SecretVerdict::Clean {
        return redacted;
    }
    redacted_marker(text)
}

fn safe_artifact_slug(raw: &str, fallback: &str) -> String {
    let mut slug = String::new();
    let mut prev_dash = false;
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !slug.is_empty() {
            slug.push('-');
            prev_dash = true;
        }
        if slug.len() >= 48 {
            break;
        }
    }
    let trimmed = slug.trim_matches('-');
    if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed.to_string()
    }
}

fn safe_branch_name(raw: Option<&str>, fallback_slug: &str) -> String {
    let candidate = raw.map(str::trim).unwrap_or_default();
    if !candidate.is_empty()
        && candidate.len() <= 64
        && !candidate.contains("..")
        && !candidate.starts_with('/')
        && !candidate.ends_with('/')
        && candidate.as_bytes()[0].is_ascii_alphanumeric()
        && candidate
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-' | '/'))
    {
        return candidate.to_string();
    }
    format!("feat/{fallback_slug}")
}

fn escape_html_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            other => out.push(other),
        }
    }
    out
}

fn render_wireframe_preview_html(title: &str, summary: &str, sections: &[String]) -> String {
    let escaped_title = escape_html_text(title);
    let escaped_summary = escape_html_text(summary);
    let section_cards = if sections.is_empty() {
        "<section class=\"panel\"><h2>개요</h2><p>그룹 대화에서 도출된 핵심 화면 흐름과 컴포넌트를 배치하세요.</p></section>"
            .to_string()
    } else {
        sections
            .iter()
            .enumerate()
            .map(|(idx, item)| {
                format!(
                    "<section class=\"panel\"><h2>{}. {}</h2><div class=\"placeholder\"></div></section>",
                    idx + 1,
                    escape_html_text(item)
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    format!(
        "<!doctype html>\n<html lang=\"ko\">\n<head>\n<meta charset=\"utf-8\"/>\n<meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"/>\n<title>{escaped_title}</title>\n<style>body{{font-family:-apple-system,BlinkMacSystemFont,sans-serif;margin:0;padding:32px;background:#f8fafc;color:#0f172a}}main{{max-width:960px;margin:0 auto}}header{{border-bottom:1px solid #cbd5e1;padding-bottom:16px;margin-bottom:24px}}h1{{margin:0 0 8px;font-size:24px}}p.summary{{margin:0;color:#475569;line-height:1.5}}.grid{{display:grid;grid-template-columns:repeat(auto-fit,minmax(260px,1fr));gap:16px}}.panel{{background:#ffffff;border:1px dashed #94a3b8;border-radius:12px;padding:16px}}.panel h2{{margin:0 0 12px;font-size:15px}}.placeholder{{height:120px;border-radius:8px;background:#e2e8f0}}</style>\n</head>\n<body>\n<main>\n<header><h1>{escaped_title}</h1><p class=\"summary\">{escaped_summary}</p></header>\n<div class=\"grid\">\n{section_cards}\n</div>\n</main>\n</body>\n</html>\n"
    )
}

fn write_room_artifact_file(
    data_dir: &Path,
    room_id: &str,
    filename: &str,
    contents: &str,
) -> Result<(PathBuf, String), String> {
    let safe_room = safe_artifact_slug(room_id, "room");
    let artifacts_dir = data_dir.join("rooms").join(&safe_room).join("artifacts");
    fs::create_dir_all(&artifacts_dir)
        .map_err(|err| format!("Failed to create artifacts dir: {err}"))?;
    let target = artifacts_dir.join(filename);
    fs::write(&target, contents.as_bytes())
        .map_err(|err| format!("Failed to write artifact: {err}"))?;
    let rel_ref = format!("rooms/{safe_room}/artifacts/{filename}");
    Ok((target, rel_ref))
}

fn merge_card_option_params(
    card: &Value,
    option_id: Option<&str>,
    action_kind: &str,
    user_params: Option<&Map<String, Value>>,
) -> Result<Map<String, Value>, (StatusCode, &'static str, String)> {
    let mut merged = Map::new();
    let parsed_options: Option<Vec<Value>> = card
        .get("optionsJson")
        .and_then(Value::as_str)
        .and_then(|raw| serde_json::from_str::<Vec<Value>>(raw).ok());

    if action_kind != "dismiss" || option_id.is_some() {
        let options = parsed_options
            .filter(|opts| !opts.is_empty())
            .ok_or_else(|| {
                (
                    StatusCode::BAD_REQUEST,
                    "invalid_card_options",
                    "Card has no valid proposed options for this action".to_string(),
                )
            })?;
        let matched = if let Some(opt_id) = option_id {
            let opt = options
                .iter()
                .find(|opt| opt.get("optionId").and_then(Value::as_str) == Some(opt_id))
                .ok_or_else(|| {
                    (
                        StatusCode::BAD_REQUEST,
                        "invalid_option_id",
                        format!("Option '{opt_id}' does not exist on this card"),
                    )
                })?;
            if opt.get("actionKind").and_then(Value::as_str) != Some(action_kind) {
                return Err((
                    StatusCode::BAD_REQUEST,
                    "option_action_mismatch",
                    format!("Option '{opt_id}' does not match actionKind '{action_kind}'"),
                ));
            }
            opt
        } else {
            let matches: Vec<&Value> = options
                .iter()
                .filter(|opt| opt.get("actionKind").and_then(Value::as_str) == Some(action_kind))
                .collect();
            match matches.as_slice() {
                [] => {
                    return Err((
                        StatusCode::BAD_REQUEST,
                        "action_not_proposed",
                        format!("actionKind '{action_kind}' was not proposed on this card"),
                    ));
                }
                [single] => *single,
                _ => {
                    return Err((
                        StatusCode::BAD_REQUEST,
                        "option_id_required",
                        format!(
                            "Multiple proposed options match actionKind '{action_kind}'; specify optionId"
                        ),
                    ));
                }
            }
        };
        if let Some(default_params) = matched.get("params").and_then(Value::as_object) {
            for (k, v) in default_params {
                merged.insert(k.clone(), v.clone());
            }
        }
    }
    if let Some(supplied) = user_params {
        for (k, v) in supplied {
            merged.insert(k.clone(), v.clone());
        }
    }
    Ok(merged)
}

fn room_member_ids(room: &Value) -> Vec<String> {
    room["members"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default()
}

async fn refuse_non_member_bot_override(
    ctx: &Batch3Context<'_>,
    room: &Value,
    room_id: &str,
    override_bot_id: Option<String>,
) -> Option<Response<Full<Bytes>>> {
    let requested = override_bot_id?;
    let members = room_member_ids(room);
    let canonical = if members.iter().any(|m| m == &requested) {
        requested.clone()
    } else {
        let lookup = requested.clone();
        match run_db(ctx.db, move |db| db.get_bot(&lookup)).await {
            Ok(bot) => bot["botId"].as_str().unwrap_or(&requested).to_string(),
            Err(af_desk_db::DbError::NotFound { .. }) => requested.clone(),
            Err(err) => return Some(db_error_response(err, &ctx.as_batch1())),
        }
    };
    if members.iter().any(|m| m == &canonical) {
        return None;
    }
    Some(ctx.err(
        StatusCode::FORBIDDEN,
        "bot_not_room_member",
        &format!("Bot {canonical} is not an invited member of room {room_id}"),
    ))
}

async fn handle_room_card_commit(
    room_id: &str,
    card_id: &str,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    let body = match ctx.parse_json() {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let Some(action_kind) = body
        .get("actionKind")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|k| ALLOWED_ACTION_KINDS.contains(k))
    else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_action_kind",
            &format!(
                "actionKind must be one of: {}",
                ALLOWED_ACTION_KINDS.join(", ")
            ),
        );
    };
    let option_id = body
        .get("optionId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let user_params = match body.get("params") {
        None | Some(Value::Null) => None,
        Some(Value::Object(map)) => Some(map.clone()),
        Some(_) => {
            return ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_params",
                "params must be a JSON object",
            );
        }
    };

    let _card_commit_guard = ctx
        .state
        .card_commit_lock(room_id, card_id)
        .lock_owned()
        .await;

    let rid_load = room_id.to_string();
    let cid_load = card_id.to_string();
    let loaded = run_db(ctx.db, move |db| {
        let room = db.get_p4_room(&rid_load)?;
        let card = db.get_p4_room_owner_card(&rid_load, &cid_load)?;
        let room_tainted =
            room["taint"].as_i64().unwrap_or(0) != 0 || db.is_p4_room_tainted(&rid_load)?;
        Ok((room, card, room_tainted))
    })
    .await;
    let (room, card, room_tainted) = match loaded {
        Ok(triple) => triple,
        Err(err) => return db_error_response(err, &b1),
    };

    if room["state"].as_str() == Some("ARCHIVED") {
        return ctx.err(
            StatusCode::CONFLICT,
            "room_archived",
            "Cannot commit cards in an archived room",
        );
    }

    if card["kind"].as_str() != Some("action_proposal") {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "card_not_action_proposal",
            "Only action_proposal cards can be committed",
        );
    }
    match card["status"].as_str().unwrap_or("pending") {
        "committed" | "dismissed" => {
            return ctx.err(
                StatusCode::CONFLICT,
                "card_already_settled",
                "Action proposal card has already been settled",
            );
        }
        "expired" => {
            let rid_exp = room_id.to_string();
            let cid_exp = card_id.to_string();
            let act_exp = action_kind.to_string();
            let settle_err = run_db(ctx.db, move |db| {
                db.settle_p4_room_owner_card(&rid_exp, &cid_exp, "committed", &act_exp, None)
            })
            .await;
            if let Err(err) = settle_err {
                sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                return db_error_response(err, &b1);
            }
            return ctx.err(
                StatusCode::GONE,
                "card_expired",
                "Action proposal card has expired",
            );
        }
        _ => {}
    }

    let params = match merge_card_option_params(
        &card,
        option_id.as_deref(),
        action_kind,
        user_params.as_ref(),
    ) {
        Ok(map) => map,
        Err((status, code, msg)) => return ctx.err(status, code, &msg),
    };

    let param_str = |key: &str| -> Option<String> {
        params
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
    };

    let mut created_file_to_cleanup: Option<PathBuf> = None;
    let mut delegated_to_compensate: Option<(String, String, PathBuf)> = None;
    let (next_status, committed_ref, execution): (&str, Option<String>, Value) = match action_kind {
        "dismiss" => (
            "dismissed",
            None,
            json!({
                "actionKind": "dismiss",
                "provenance": "user",
                "status": "dismissed",
            }),
        ),
        "save_research_artifact" => {
            let title = redact_card_artifact_text(
                param_str("title")
                    .as_deref()
                    .or_else(|| card["reason"].as_str())
                    .unwrap_or("Research Summary"),
            );
            let fallback_body = room["messages"]
                .as_array()
                .and_then(|msgs| {
                    msgs.iter()
                        .rev()
                        .find(|m| m["senderRole"].as_str() == Some("assistant"))
                        .and_then(|m| m["content"].as_str())
                })
                .or_else(|| card["prompt"].as_str())
                .or_else(|| card["reason"].as_str())
                .unwrap_or("No research content supplied.");
            let body_text =
                redact_card_artifact_text(param_str("content").as_deref().unwrap_or(fallback_body));
            let markdown = format!("# {title}\n\n{body_text}\n");
            let slug = safe_artifact_slug(&title, "research-report");
            let short_id: String = new_uuid().chars().take(8).collect();
            let filename = format!("{slug}-{short_id}.md");
            let data_dir = ctx.data_dir.to_path_buf();
            let rid_file = room_id.to_string();
            let md_for_io = markdown.clone();
            let write_res = tokio::task::spawn_blocking(move || {
                write_room_artifact_file(&data_dir, &rid_file, &filename, &md_for_io)
            })
            .await;
            let (abs_path, rel_ref) = match write_res {
                Ok(Ok(pair)) => pair,
                Ok(Err(msg)) => {
                    return ctx.err(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "artifact_write_failed",
                        &msg,
                    );
                }
                Err(err) => {
                    return ctx.err(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "artifact_write_failed",
                        &err.to_string(),
                    );
                }
            };
            created_file_to_cleanup = Some(abs_path);
            let exec = json!({
                "actionKind": "save_research_artifact",
                "provenance": "user",
                "artifactPath": rel_ref,
                "title": title,
                "byteLen": markdown.len(),
            });
            ("committed", Some(rel_ref), exec)
        }
        "generate_wireframe_preview" => {
            let title = redact_card_artifact_text(
                param_str("title")
                    .as_deref()
                    .or_else(|| card["reason"].as_str())
                    .unwrap_or("Wireframe Preview"),
            );
            let summary = redact_card_artifact_text(
                param_str("summary")
                    .as_deref()
                    .or_else(|| card["prompt"].as_str())
                    .unwrap_or("그룹 대화 기반 화면 와이어프레임 프리뷰"),
            );
            let sections: Vec<String> = params
                .get("sections")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(redact_card_artifact_text)
                        .filter(|s| !s.trim().is_empty())
                        .take(12)
                        .collect()
                })
                .unwrap_or_default();
            let html = render_wireframe_preview_html(&title, &summary, &sections);
            let slug = safe_artifact_slug(&title, "wireframe");
            let short_id: String = new_uuid().chars().take(8).collect();
            let filename = format!("{slug}-wireframe-{short_id}.html");
            let data_dir = ctx.data_dir.to_path_buf();
            let rid_file = room_id.to_string();
            let html_for_io = html.clone();
            let write_res = tokio::task::spawn_blocking(move || {
                write_room_artifact_file(&data_dir, &rid_file, &filename, &html_for_io)
            })
            .await;
            let (abs_path, rel_ref) = match write_res {
                Ok(Ok(pair)) => pair,
                Ok(Err(msg)) => {
                    return ctx.err(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "artifact_write_failed",
                        &msg,
                    );
                }
                Err(err) => {
                    return ctx.err(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "artifact_write_failed",
                        &err.to_string(),
                    );
                }
            };
            created_file_to_cleanup = Some(abs_path);
            let exec = json!({
                "actionKind": "generate_wireframe_preview",
                "provenance": "user",
                "previewPath": rel_ref,
                "title": title,
                "byteLen": html.len(),
            });
            ("committed", Some(rel_ref), exec)
        }
        "start_coding_new_branch" => {
            if let Some(refusal) =
                refuse_non_member_bot_override(ctx, &room, room_id, param_str("botId")).await
            {
                return refusal;
            }
            let requested_project_id = param_str("projectId");
            let resolved_project = if let Some(mut pid) = requested_project_id.clone() {
                match run_db(ctx.db, move |db| {
                    Registry::aliases(db)?.storage_id(&mut pid);
                    db.get_project(&pid)
                })
                .await
                {
                    Ok(project) => Some(project),
                    Err(err) => return db_error_response(err, &b1),
                }
            } else {
                None
            };
            let params_val = Value::Object(params.clone());
            let target_paths = match extract_delegation_target_paths(&params_val) {
                Ok(paths) => paths,
                Err(msg) => return ctx.err(StatusCode::BAD_REQUEST, "invalid_request", msg),
            };
            if let Some(ref project) = resolved_project
                && let Err((status, code, msg)) =
                    check_project_allows_code_delegation(project, target_paths.as_deref())
            {
                return ctx.err(status, code, &msg);
            }
            let title_hint = param_str("title")
                .or_else(|| card["reason"].as_str().map(ToString::to_string))
                .unwrap_or_else(|| "room-feature".to_string());
            let slug = safe_artifact_slug(&title_hint, "room-feature");
            let branch_name = safe_branch_name(param_str("branchName").as_deref(), &slug);
            let task = redact_card_artifact_text(
                param_str("task")
                    .as_deref()
                    .or_else(|| card["prompt"].as_str())
                    .or_else(|| card["reason"].as_str())
                    .unwrap_or("Implement proposed changes"),
            );
            let origin_bot_id = param_str("botId")
                .or_else(|| card["botId"].as_str().map(ToString::to_string))
                .or_else(|| {
                    room["members"]
                        .as_array()
                        .and_then(|arr| arr.first())
                        .and_then(Value::as_str)
                        .map(ToString::to_string)
                })
                .unwrap_or_default();
            if origin_bot_id.is_empty() {
                return ctx.err(
                    StatusCode::BAD_REQUEST,
                    "bot_id_required",
                    "A card delegation needs a target bot to evaluate the delegation policy",
                );
            }
            let policy_bot_id = origin_bot_id.clone();
            let policy_repo = resolved_project
                .as_ref()
                .map(|p| p.id.clone())
                .unwrap_or_else(|| format!("room:{room_id}"));
            let card_project_id = resolved_project.as_ref().map(|p| p.id.clone());
            let card_host_mode = ctx.host_state.current_mode();
            let policy_check = run_db(ctx.db, move |db| {
                let bot = db.get_bot(&policy_bot_id)?;
                let canonical_bot_id = bot["botId"].as_str().unwrap_or(&policy_bot_id).to_string();
                let bot_paused = crate::policy_shadow::is_bot_scope_paused(db, &canonical_bot_id);
                let project_paused = card_project_id
                    .as_deref()
                    .is_some_and(|pid| crate::policy_shadow::is_project_scope_paused(db, pid));
                let stop_res = crate::policy_shadow::enforce_stop_policy(
                    db,
                    card_host_mode,
                    bot_paused,
                    project_paused,
                );
                let decision = db.evaluate_af_delegation_policy(
                    &canonical_bot_id,
                    &policy_repo,
                    room_tainted,
                    None,
                )?;
                Ok((canonical_bot_id, stop_res, decision))
            })
            .await;
            let (policy_bot, stop_res, decision) = match policy_check {
                Ok(res) => res,
                Err(err) => return db_error_response(err, &b1),
            };
            if let Err(reason) = stop_res {
                return crate::policy_shadow::stop_deny_http_response(
                    reason,
                    ctx.csp_host,
                    ctx.skip_csp,
                );
            }
            if decision.effect == DecisionEffect::Deny {
                return delegation_policy_denied(ctx, &policy_bot, &decision.reason_code);
            }
            let project_ref = resolved_project
                .as_ref()
                .map(|p| p.id.as_str())
                .unwrap_or("unscoped")
                .to_string();
            let outcome = start_af_delegation(
                ctx.db,
                ctx.realtime,
                ctx.data_dir,
                AfDelegationParams {
                    origin: DelegationOrigin::Room {
                        room_id: room_id.to_string(),
                        card_id: Some(card_id.to_string()),
                        bot_id: policy_bot,
                    },
                    project: resolved_project,
                    title: redact_card_artifact_text(&title_hint),
                    task,
                    branch_name: branch_name.clone(),
                    provider: param_str("provider"),
                    composition: param_str("composition"),
                    model: param_str("model"),
                    effort: param_str("effort"),
                    managed: params
                        .get("managed")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    taint: room_tainted,
                    approval_binding: None,
                    target_paths,
                },
                ctx.state.subscribe_shutdown(),
            )
            .await;
            if let Some(refusal) = delegation_refusal_response(&outcome, ctx) {
                return refusal;
            }
            match outcome {
                AfDelegationOutcome::Delegated {
                    delegation_id,
                    request_id,
                    af_run_id,
                    status,
                    project_id,
                    project_name,
                    project_path,
                    branch,
                    worktree,
                    tainted,
                    prefill,
                } => {
                    ctx.state.notify_af_start(Some(&project_path), None);
                    delegated_to_compensate =
                        Some((delegation_id.clone(), af_run_id.clone(), project_path));
                    let target_ref = format!("af_run:{project_id}:{af_run_id}");
                    let exec = json!({
                        "actionKind": "start_coding_new_branch",
                        "provenance": "user",
                        "delegated": true,
                        "delegationId": delegation_id,
                        "requestId": request_id,
                        "afRunId": af_run_id,
                        "status": status,
                        "projectId": project_id,
                        "projectName": project_name,
                        "branch": branch,
                        "worktree": worktree,
                        "taint": i64::from(tainted),
                        "tainted": tainted,
                        "targetSurface": "af_run",
                        "prefill": prefill,
                    });
                    ("committed", Some(target_ref), exec)
                }
                AfDelegationOutcome::FallbackPrefill {
                    fallback_reason_code,
                    reason,
                    tainted,
                    prefill,
                } => {
                    let target_ref = format!("session_start:{project_ref}:{branch_name}");
                    let exec = json!({
                        "actionKind": "start_coding_new_branch",
                        "provenance": "user",
                        "delegated": false,
                        "reason": reason,
                        "fallbackReasonCode": fallback_reason_code,
                        "taint": i64::from(tainted),
                        "tainted": tainted,
                        "requiresHumanConfirmation": true,
                        "targetSurface": "session_start",
                        "prefill": prefill,
                    });
                    ("committed", Some(target_ref), exec)
                }
            }
        }
        "create_new_project" => {
            let name = redact_card_artifact_text(
                param_str("name")
                    .or_else(|| param_str("projectName"))
                    .as_deref()
                    .or_else(|| card["reason"].as_str())
                    .unwrap_or("New Project"),
            );
            let slug =
                safe_artifact_slug(param_str("slug").as_deref().unwrap_or(&name), "new-project");
            let summary = redact_card_artifact_text(
                param_str("summary")
                    .as_deref()
                    .or_else(|| card["prompt"].as_str())
                    .unwrap_or(&name),
            );
            let starter_prompt = redact_card_artifact_text(
                param_str("starterPrompt").as_deref().unwrap_or(&summary),
            );
            let target_ref = format!("project_create:{slug}");
            let exec = json!({
                "actionKind": "create_new_project",
                "provenance": "user",
                "requiresHumanConfirmation": true,
                "targetSurface": "project_create",
                "prefill": {
                    "name": name,
                    "slug": slug,
                    "summary": summary,
                    "starterPrompt": starter_prompt,
                    "sourceRoomId": room_id,
                    "sourceCardId": card_id,
                },
            });
            ("committed", Some(target_ref), exec)
        }
        "continue_with_bot" => {
            if let Some(refusal) =
                refuse_non_member_bot_override(ctx, &room, room_id, param_str("botId")).await
            {
                return refusal;
            }
            let target_bot_id = param_str("botId")
                .or_else(|| card["botId"].as_str().map(ToString::to_string))
                .or_else(|| {
                    room["members"]
                        .as_array()
                        .and_then(|arr| arr.first())
                        .and_then(Value::as_str)
                        .map(ToString::to_string)
                });
            let Some(bot_id) = target_bot_id else {
                return ctx.err(
                    StatusCode::BAD_REQUEST,
                    "bot_id_required",
                    "No target botId available for continue_with_bot",
                );
            };
            let bot_check_id = bot_id.clone();
            let bot = match run_db(ctx.db, move |db| db.get_bot(&bot_check_id)).await {
                Ok(b) => b,
                Err(err) => return db_error_response(err, &b1),
            };
            let prompt = redact_card_artifact_text(
                param_str("prompt")
                    .as_deref()
                    .or_else(|| card["prompt"].as_str())
                    .or_else(|| card["reason"].as_str())
                    .unwrap_or("그룹 대화 내용을 이어서 진행해 주세요."),
            );
            let target_ref = format!("bot:{bot_id}");
            let exec = json!({
                "actionKind": "continue_with_bot",
                "provenance": "user",
                "targetSurface": "bot_chat",
                "prefill": {
                    "botId": bot_id,
                    "displayName": bot["displayName"],
                    "prompt": prompt,
                    "sourceRoomId": room_id,
                    "sourceCardId": card_id,
                },
            });
            ("committed", Some(target_ref), exec)
        }
        _ => {
            return ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_action_kind",
                "Unsupported actionKind",
            );
        }
    };

    let rid_settle = room_id.to_string();
    let cid_settle = card_id.to_string();
    let status_owned = next_status.to_string();
    let action_owned = action_kind.to_string();
    let ref_owned = committed_ref.clone();
    let settled = run_db(ctx.db, move |db| {
        db.settle_p4_room_owner_card(
            &rid_settle,
            &cid_settle,
            &status_owned,
            &action_owned,
            ref_owned.as_deref(),
        )
    })
    .await;

    match settled {
        Ok(settlement) => {
            let metrics_enabled = crate::decision_metrics::is_enabled();
            if metrics_enabled && next_status == "committed" {
                let (rid, card_owned, option_owned) =
                    (room_id.to_string(), card.clone(), option_id.clone());
                let _ = run_db(ctx.db, move |db| {
                    crate::decision_metrics::record_room_selection(
                        db,
                        metrics_enabled,
                        &rid,
                        &card_owned,
                        option_owned.as_deref(),
                    );
                    Ok(())
                })
                .await;
            }
            sync_db_events_and_notify(ctx.db, ctx.realtime).await;
            json_response_opts(
                StatusCode::OK,
                &json!({
                    "ok": true,
                    "provenance": "user",
                    "card": settlement.card,
                    "room": settlement.room,
                    "execution": execution,
                }),
                ctx.csp_host,
                ctx.skip_csp,
            )
        }
        Err(err) => {
            if let Some((delegation_id, af_run_id, project_path)) = delegated_to_compensate
                && let Err(abort_err) = abort_af_delegation_best_effort(
                    ctx.db,
                    ctx.realtime,
                    ctx.data_dir,
                    &project_path,
                    &delegation_id,
                    &af_run_id,
                    "card_settlement_failed",
                )
                .await
            {
                eprintln!(
                    "failed to mark af abort pending for card compensation delegation={delegation_id}: {abort_err}"
                );
            }
            if let Some(path) = created_file_to_cleanup
                && let Err(rm_err) = fs::remove_file(&path)
            {
                eprintln!(
                    "failed to remove uncommitted room artifact {}: {rm_err}",
                    path.display()
                );
            }
            sync_db_events_and_notify(ctx.db, ctx.realtime).await;
            db_error_response(err, &b1)
        }
    }
}

fn library_sha256_or_null(raw: &Value) -> Value {
    match raw.as_str() {
        Some(s)
            if s.len() == 64
                && s.bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()) =>
        {
            Value::String(s.to_string())
        }
        _ => Value::Null,
    }
}

fn page_library_entry(page: &Value) -> Value {
    json!({
        "id": page["pageId"],
        "botId": page["botId"],
        "category": "pages",
        "subtype": "bot_page",
        "title": page["title"],
        "integrity": "DRAFT",
        "expectedSha256": library_sha256_or_null(&page["compiledSha256"]),
        "observedSha256": Value::Null,
        "visibility": page["visibility"],
        "version": page["currentVersion"],
        "updatedAt": page["updatedAt"],
    })
}

fn playbook_library_entry(playbook: &Value) -> Value {
    let expected = library_sha256_or_null(&playbook["playbookSha256"]);
    let approved = playbook["status"] == "owner_approved";
    let integrity = match (approved, expected.is_null()) {
        (true, false) => "SEALED",
        (true, true) => "TAMPERED",
        (false, _) => "DRAFT",
    };
    let mut entry = json!({
        "id": playbook["playbookId"],
        "botId": playbook["botId"],
        "category": "apps",
        "subtype": "playbook",
        "title": playbook["name"],
        "integrity": integrity,
        "expectedSha256": expected,
        "observedSha256": Value::Null,
        "updatedAt": playbook["updatedAt"],
    });
    if integrity == "TAMPERED" {
        entry["tamperReason"] = json!("approved_app_missing_valid_digest");
    }
    entry
}

const MAX_RENDERED_LIBRARY_ROWS: usize = 50;

fn collect_library_entries_for_bot(
    db: &af_desk_db::DeskDb,
    bot_id: &str,
) -> Result<Vec<Value>, af_desk_db::DbError> {
    let pages = db.list_bot_pages(bot_id)?;
    let playbooks = db.list_bot_playbooks(bot_id)?;
    let mut entries = Vec::with_capacity(pages.len() + playbooks.len());
    entries.extend(pages.iter().map(page_library_entry));
    entries.extend(playbooks.iter().map(playbook_library_entry));
    Ok(entries)
}

fn sort_and_cap_library_entries(entries: &mut Vec<Value>) {
    entries.sort_by(|a, b| {
        let a_at = a["updatedAt"].as_i64().unwrap_or(i64::MIN);
        let b_at = b["updatedAt"].as_i64().unwrap_or(i64::MIN);
        b_at.cmp(&a_at).then_with(|| {
            a["id"]
                .as_str()
                .unwrap_or_default()
                .cmp(b["id"].as_str().unwrap_or_default())
        })
    });
    entries.truncate(MAX_RENDERED_LIBRARY_ROWS);
}

fn parse_health_summary_days(raw: Option<&str>) -> Result<u32, String> {
    let Some(raw) = raw else {
        return Ok(DEFAULT_HEALTH_WINDOW_DAYS);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("days must be an integer between 1 and 90".to_string());
    }
    let parsed = trimmed
        .parse::<u32>()
        .map_err(|_| "days must be an integer between 1 and 90".to_string())?;
    if !(MIN_HEALTH_WINDOW_DAYS..=MAX_HEALTH_WINDOW_DAYS).contains(&parsed) {
        return Err("days must be an integer between 1 and 90".to_string());
    }
    Ok(parsed)
}

fn exec_host_option(row: &Value) -> Value {
    let local = row["kind"] == "local";
    let state = match row["state"].as_str() {
        Some("ready") if !local => "server_required",
        Some(state) => state,
        None => "unreachable",
    };
    json!({
        "hostId": row["hostId"],
        "kind": row["kind"],
        "label": row["label"],
        "address": row["address"],
        "state": state,
        "selectable": local && state == "ready"
    })
}

fn create_option_hosts(rows: &[Value]) -> Vec<Value> {
    let mut hosts: Vec<Value> = rows.iter().map(exec_host_option).collect();
    if !hosts.iter().any(|host| host["hostId"] == "local") {
        let local = json!({
            "hostId": "local",
            "kind": "local",
            "label": "로컬 Mac (macOS)",
            "address": "127.0.0.1",
            "state": "ready",
            "selectable": true
        });
        hosts.insert(0, local);
    }
    hosts
}

pub async fn handle(
    method: &Method,
    path: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let sub = path.strip_prefix("/bots").unwrap_or(path);
    let b1 = ctx.as_batch1();
    let q = parse_query_map(ctx.raw_query);

    if sub == "/rooms" || sub.starts_with("/rooms/") {
        return handle_rooms_route(method, sub, ctx, &q).await;
    }

    if let Some(resp) = crate::bot_knowledge_folder::handle_registry_route(method, sub, ctx).await {
        return Some(resp);
    }

    if sub.is_empty() || sub == "/" {
        if *method == Method::GET {
            let include_archived = q
                .get("includeArchived")
                .or_else(|| q.get("include_archived"))
                .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
            let direct_api = Arc::clone(&ctx.state.bot.direct_api);
            let scope = crate::routes_batch3::request_read_scope(ctx);
            let res = run_db(ctx.db, move |db| {
                let mut bots = db.list_bots_with_archived(include_archived)?;
                crate::mobile_project_scope::retain_rows_in_scope(db, &scope, &mut bots)?;
                crate::bot_write_scope::with_effective_write_scopes(db, &direct_api, bots)
            })
            .await;
            return Some(match res {
                Ok(bots) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "bots": bots }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
        if *method == Method::POST {
            let body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let grants_capabilities = body
                .get("capabilities")
                .is_some_and(|list| !list.is_null() && *list != json!([]));
            if grants_capabilities && let Err(resp) = check_capability_change_access(ctx) {
                return Some(*resp);
            }
            let bots_root = default_bots_root(ctx);
            let create_actor = ctx.actor.to_string();
            let direct_api = Arc::clone(&ctx.state.bot.direct_api);
            let res = run_db(ctx.db, move |db| {
                let bot = db.create_bot_with_actor(&body, &create_actor)?;
                if let Some(bot_id) = bot.get("botId").and_then(Value::as_str) {
                    let slug = bot.get("slug").and_then(Value::as_str).unwrap_or("");
                    let origin_template_id = bot.get("originTemplateId").and_then(Value::as_str);
                    if let Err(err) = ensure_default_skills_for_bot(
                        db,
                        &bots_root,
                        bot_id,
                        slug,
                        origin_template_id,
                    ) {
                        eprintln!("Default skill auto-equip warning for bot {bot_id}: {err}");
                    }
                }
                crate::bot_write_scope::with_effective_write_scope(db, &direct_api, bot)
            })
            .await;
            return Some(match res {
                Ok(bot) => json_response_opts(
                    StatusCode::CREATED,
                    &json!({ "bot": bot }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
    }

    match (method, sub) {
        (&Method::GET, "/health-summary") => {
            let days = match parse_health_summary_days(q.get("days").map(String::as_str)) {
                Ok(days) => days,
                Err(msg) => {
                    return Some(ctx.err(StatusCode::BAD_REQUEST, "invalid_window_days", &msg));
                }
            };
            let scope = crate::routes_batch3::request_read_scope(ctx);
            let res = run_db(ctx.db, move |db| {
                if !scope.is_restricted() {
                    return db.bot_skill_health_summary(days);
                }
                let mut bots = db.list_bots()?;
                crate::mobile_project_scope::retain_rows_in_scope(db, &scope, &mut bots)?;
                let visible = bots
                    .iter()
                    .filter_map(|bot| bot["botId"].as_str().map(ToString::to_string))
                    .collect();
                db.bot_skill_health_summary_for_bots(days, &visible)
            })
            .await;
            return Some(match res {
                Ok(report) => {
                    json_response_opts(StatusCode::OK, &report, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => db_error_response(err, &b1),
            });
        }
        (_, "/health-summary") => {
            return Some(ctx.err(
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "GET is required for /api/bots/health-summary",
            ));
        }
        (&Method::POST, "/hill-climb-runs") => {
            return Some(handle_post_hill_climb_runs(ctx).await);
        }
        (&Method::GET, "/status") => {
            let scope = crate::routes_batch3::request_read_scope(ctx);
            let res = run_db(ctx.db, move |db| {
                let mut bots = db.list_bots()?;
                crate::mobile_project_scope::retain_rows_in_scope(db, &scope, &mut bots)?;
                let (estop, updated_at) = db.get_estop()?;
                Ok(json!({ "ok": true, "estop": estop, "updatedAt": updated_at, "botCount": bots.len() }))
            })
            .await;
            return Some(match res {
                Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            });
        }
        (&Method::POST, "/estop") => {
            let body = match ctx.parse_json_or_empty() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let enabled = body
                .get("active")
                .or_else(|| body.get("enabled"))
                .or_else(|| body.get("estop"))
                .and_then(Value::as_bool)
                .unwrap_or(true);
            if !enabled && !crate::http_primitives::is_owner_approval_actor(ctx.actor) {
                return Some(ctx.err(
                    StatusCode::FORBIDDEN,
                    "biometric_required",
                    "Releasing the E-STOP from this session requires a verified biometric signature, which this host cannot check yet. Release it from the desktop.",
                ));
            }
            let res = if enabled {
                let r = crate::policy_shadow::activate_estop_and_sweep(
                    ctx.db,
                    &ctx.state.session,
                    ctx.realtime,
                )
                .await;
                if r.is_ok() {
                    crate::project_materials::doc_draft_sweep::sweep_stale_doc_draft_artifacts_best_effort(
                        ctx.db,
                        ctx.data_dir,
                    )
                    .await;
                }
                r
            } else {
                let r = run_db(ctx.db, move |db| db.set_estop(false)).await;
                if r.is_ok() {
                    crate::orchestration::fleet_runtime::sync_global_hold_with_estop(
                        ctx.db,
                        &ctx.state.orchestration().fleet,
                    )
                    .await;
                    ctx.realtime.computer_use.clear_estop_state();
                }
                r
            };
            return Some(match res {
                Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            });
        }
        (&Method::POST, "/estop/release-challenge")
        | (&Method::POST, "/tickets/biometric-challenge") => {
            return Some(json_response_opts(
                StatusCode::OK,
                &json!({ "challenge": new_uuid(), "expiresInSeconds": 120 }),
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        (&Method::GET, "/create-options") => {
            let res = run_db(ctx.db, |db| db.list_exec_hosts()).await;
            let data_dir = ctx.db.data_dir().unwrap_or(ctx.data_dir);
            return Some(match res {
                Ok(rows) => json_response_opts(
                    StatusCode::OK,
                    &json!({
                        "kinds": ["primary", "specialist", "ephemeral"],
                        "autonomyLevels": [0, 1, 2, 3],
                        "hosts": create_option_hosts(&rows),
                        "importCandidates": bot_local_import::candidates(data_dir)
                    }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
        (&Method::GET, "/hosts") => {
            let res = run_db(ctx.db, |db| db.list_exec_hosts()).await;
            return Some(match res {
                Ok(mut hosts) => {
                    if hosts.is_empty() {
                        hosts.push(json!({
                            "hostId": "local",
                            "kind": "local",
                            "label": "Local",
                            "state": "ready"
                        }));
                    }
                    json_response_opts(
                        StatusCode::OK,
                        &json!({ "hosts": hosts }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    )
                }
                Err(err) => db_error_response(err, &b1),
            });
        }
        (&Method::POST, "/hosts") => {
            let body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let res = run_db(ctx.db, move |db| db.upsert_exec_host(&body)).await;
            return Some(match res {
                Ok(mut v) => {
                    let host = exec_host_option(&v);
                    v["host"] = host;
                    json_response_opts(StatusCode::CREATED, &v, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => db_error_response(err, &b1),
            });
        }
        (&Method::GET, "/board") => {
            let strict_snapshot = match q.get("view") {
                None => false,
                Some(view) if view == "snapshot" => true,
                Some(_) => {
                    return Some(ctx.err(
                        StatusCode::BAD_REQUEST,
                        "invalid_view",
                        "view must be 'snapshot'",
                    ));
                }
            };
            let query = match af_desk_db::work_board::WorkBoardQuery::from_params(&q) {
                Ok(query) => query,
                Err(err) => return Some(db_error_response(err, &b1)),
            };
            let direct_api = Arc::clone(&ctx.state.bot.direct_api);
            let scope = crate::routes_batch3::request_read_scope(ctx);
            let state = Arc::clone(ctx.state);
            let res = run_db(ctx.db, move |db| {
                let aliases = scope.aliases_in(db)?;
                let snapshot = db.work_board_snapshot(
                    &query,
                    state.work_board_epoch,
                    &state.work_board_seq,
                    |project_id| scope.allows_or_projectless(Some(project_id), &aliases),
                )?;
                if strict_snapshot {
                    return Ok(snapshot);
                }
                let mut bots = db.list_bots()?;
                crate::mobile_project_scope::retain_rows_in_scope(db, &scope, &mut bots)?;
                let bots =
                    crate::bot_write_scope::with_effective_write_scopes(db, &direct_api, bots)?;
                let approvals = skill_script_approvals::visible_approvals(
                    db,
                    &scope,
                    db.list_bot_approvals_in_projects(None, scope.allowed_in(db)?.as_deref())?,
                )?;
                let global_estop = db.get_estop()?.0;
                Ok(merge_legacy_board_snapshot(
                    snapshot,
                    bots,
                    approvals,
                    global_estop,
                ))
            })
            .await;
            return Some(match res {
                Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            });
        }
        (&Method::GET, "/library") => {
            let scope = crate::routes_batch3::request_read_scope(ctx);
            let res = run_db(ctx.db, move |db| {
                let mut bots = db.list_bots()?;
                crate::mobile_project_scope::retain_rows_in_scope(db, &scope, &mut bots)?;
                let mut entries = Vec::new();
                for bot in bots {
                    let Some(bid) = bot
                        .get("botId")
                        .and_then(Value::as_str)
                        .or_else(|| bot.get("id").and_then(Value::as_str))
                    else {
                        continue;
                    };
                    entries.extend(collect_library_entries_for_bot(db, bid)?);
                }
                sort_and_cap_library_entries(&mut entries);
                Ok(entries)
            })
            .await;
            return Some(match res {
                Ok(entries) => {
                    let total = entries.len();
                    json_response_opts(
                        StatusCode::OK,
                        &json!({ "entries": entries, "items": entries, "total": total }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    )
                }
                Err(err) => db_error_response(err, &b1),
            });
        }
        (&Method::GET, "/provider-bindings") => {
            let res = run_db(ctx.db, |db| db.list_provider_bindings()).await;
            return Some(match res {
                Ok(bindings) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "bindings": bindings }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
        (&Method::GET, "/workflows") => {
            let bot_filter = q.get("botId").filter(|s| !s.is_empty()).cloned();
            let status_filter = q.get("status").filter(|s| !s.is_empty()).cloned();
            let scope = crate::routes_batch3::request_read_scope(ctx);
            let res = run_db(ctx.db, move |db| {
                let rows = db.list_workflow_runs_in_projects(
                    bot_filter.as_deref(),
                    scope.allowed_in(db)?.as_deref(),
                )?;
                Ok(rows)
            })
            .await;
            return Some(match res {
                Ok(list) => {
                    let filtered: Vec<Value> = match status_filter.as_deref() {
                        Some(st) => list
                            .into_iter()
                            .filter(|w| w.get("status").and_then(Value::as_str) == Some(st))
                            .collect(),
                        None => list,
                    };
                    let mut payload = json!({ "workflows": filtered, "items": filtered });
                    crate::routes_batch3::bot_workflows::strip_delegation_fields(
                        &mut payload,
                        crate::routes_batch3::bot_workflows::include_delegation_from_query(
                            ctx.raw_query,
                        ),
                    );
                    json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => db_error_response(err, &b1),
            });
        }
        (&Method::GET, "/watches") => {
            let bot_filter = q.get("botId").filter(|s| !s.is_empty()).cloned();
            let scope = crate::routes_batch3::request_read_scope(ctx);
            let res = run_db(ctx.db, move |db| {
                let rows = db.list_bot_watch_cursors_in_projects(
                    bot_filter.as_deref(),
                    scope.allowed_in(db)?.as_deref(),
                )?;
                Ok(rows)
            })
            .await;
            return Some(match res {
                Ok(watches) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "watches": watches, "items": watches }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
        (&Method::POST, "/watches") => {
            let body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let is_owner = crate::http_primitives::is_owner_approval_actor(ctx.actor);
            if !is_owner && af_desk_db::write_bots::watch_body_has_precheck_keys(&body) {
                return Some(crate::http_primitives::with_no_store(json_error_opts(
                    StatusCode::FORBIDDEN,
                    "owner_required",
                    "Only the owner can configure routine precheck commands.",
                    ctx.csp_host,
                    ctx.skip_csp,
                )));
            }
            let is_toggle = body.get("action").and_then(Value::as_str) == Some("set_disabled");
            let scope = crate::routes_batch3::request_read_scope(ctx);
            let res = run_db(ctx.db, move |db| {
                let mut body = body;
                let target_pid = body
                    .pointer("/watermark/watchTarget/projectId")
                    .or_else(|| body.pointer("/spec/watchTarget/projectId"))
                    .or_else(|| body.pointer("/watchTarget/projectId"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
                let allowed = scope.allowed_in(db)?;
                let aliases = crate::features::read_api::registry::Registry::aliases(db)?;
                if let Some(pid) = target_pid {
                    let mut storage_pid = pid.clone();
                    aliases.storage_id(&mut storage_pid);
                    if let Some(ref list) = allowed
                        && !list.iter().any(|p| p == &storage_pid || p == &pid)
                    {
                        return Err(af_desk_db::DbError::NotFound {
                            code: "project_not_found",
                            message: format!("Project {pid} not found"),
                        });
                    }
                    let proj = db.get_project(&storage_pid)?;
                    if proj.archived_at.is_some() {
                        return Err(af_desk_db::DbError::Conflict {
                            code: "project_archived",
                            message: format!("Project {pid} is archived"),
                        });
                    }
                    if storage_pid != pid {
                        for ptr in [
                            "/watermark/watchTarget/projectId",
                            "/spec/watchTarget/projectId",
                            "/watchTarget/projectId",
                        ] {
                            if let Some(slot) = body.pointer_mut(ptr) {
                                *slot = json!(storage_pid);
                            }
                        }
                    }
                }
                db.upsert_bot_watch_cursor_with_access(&body, is_owner, allowed.as_deref())
            })
            .await;
            return Some(match res {
                Ok(v) => {
                    let status = if is_toggle {
                        StatusCode::OK
                    } else {
                        StatusCode::CREATED
                    };
                    json_response_opts(status, &v, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => db_error_response(err, &b1),
            });
        }
        (&Method::GET, "/backups") => {
            return Some(
                crate::routes_batch3::bot_backups_onboarding::handle_list_bot_backups(ctx).await,
            );
        }
        (&Method::POST, "/backups") => {
            let _exclusive = ctx.state.storage_gate.lock_exclusive().await;
            let db_path_opt = ctx.db.db_path().map(std::path::Path::to_path_buf);
            let db_size = db_path_opt
                .as_deref()
                .and_then(|p| fs::metadata(p).ok())
                .map(|m| m.len())
                .unwrap_or(0);
            if let Err(err) = ctx
                .state
                .disk_guard
                .ensure_free_space(ctx.data_dir, db_size)
            {
                return Some(ctx.err(
                    StatusCode::INSUFFICIENT_STORAGE,
                    "insufficient_storage",
                    &err.message,
                ));
            }
            let backup_id = new_uuid();
            let file_name = format!("backup-{backup_id}.db");
            let backups_dir = ctx.data_dir.join("backups");
            let target_path = backups_dir.join(&file_name);
            let res = if let Some(db_path) = db_path_opt {
                let target_clone = target_path.clone();
                let backups_dir_clone = backups_dir.clone();
                match tokio::task::spawn_blocking(move || {
                    let meta = af_desk_db::storage_maintenance::vacuum_into_verified_from_path(
                        &db_path,
                        &target_clone,
                    )?;
                    prune_old_backup_files(&backups_dir_clone, MAX_RETAINED_BACKUPS);
                    Ok::<_, af_desk_db::DbError>(meta)
                })
                .await
                {
                    Ok(inner) => inner,
                    Err(err) => {
                        return Some(ctx.err(
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "internal_error",
                            &err.to_string(),
                        ));
                    }
                }
            } else {
                let target_clone = target_path.clone();
                let backups_dir_clone = backups_dir.clone();
                let inner = run_db(ctx.db, move |db| db.vacuum_into_verified(&target_clone)).await;
                if inner.is_ok() {
                    prune_old_backup_files(&backups_dir_clone, MAX_RETAINED_BACKUPS);
                }
                inner
            };
            return Some(match res {
                Ok(meta) => {
                    let backup = json!({
                        "backupId": backup_id,
                        "ok": true,
                        "fileName": file_name,
                        "byteLen": meta.byte_len,
                        "integrityOk": meta.integrity_ok,
                        "foreignKeysOk": meta.foreign_keys_ok,
                    });
                    if let Ok(mut g) = ctx.state.bot_backups.lock() {
                        g.push(backup.clone());
                        if g.len() > MAX_RETAINED_BACKUPS {
                            let excess = g.len() - MAX_RETAINED_BACKUPS;
                            g.drain(0..excess);
                        }
                    }
                    json_response_opts(StatusCode::CREATED, &backup, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => db_error_response(err, &b1),
            });
        }
        (&Method::POST, "/tickets/issue") => {
            return Some(
                crate::routes_batch3::channels_ops::handle_bot_ticket_route(
                    crate::routes_batch3::channels_ops::BotTicketOp::Issue,
                    ctx,
                )
                .await,
            );
        }
        (&Method::POST, "/tickets/dispatch") => {
            return Some(
                crate::routes_batch3::channels_ops::handle_bot_ticket_route(
                    crate::routes_batch3::channels_ops::BotTicketOp::Dispatch,
                    ctx,
                )
                .await,
            );
        }
        (&Method::POST, "/backups/restore") => {
            return Some(
                crate::routes_batch3::bot_backups_onboarding::handle_restore_bot_backup(ctx, &b1)
                    .await,
            );
        }
        (&Method::POST, "/backups/memory-restore/preview") => {
            return Some(
                crate::routes_batch3::bot_backups_onboarding::handle_preview_backup_forgotten_memory(
                    ctx, &b1,
                )
                .await,
            );
        }
        (&Method::POST, "/backups/memory-restore/unforget") => {
            return Some(
                crate::routes_batch3::bot_backups_onboarding::handle_unforget_backup_memory(
                    ctx, &b1,
                )
                .await,
            );
        }
        _ => {}
    }

    if let Some(resp) =
        crate::routes_batch3::bot_templates::try_handle_bot_templates(method, sub, ctx, &b1).await
    {
        return Some(resp);
    }

    if let Some(binding_id) = sub.strip_prefix("/provider-bindings/")
        && *method == Method::PUT
    {
        let body = match ctx.parse_json() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let direct_harness = body
            .get("harness")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|raw| crate::capability::Capability::for_direct_api_runtime(raw).is_some());
        if let Some(raw) = direct_harness {
            if !crate::http_primitives::is_owner_approval_actor(ctx.actor) {
                return Some(json_error_opts(
                    StatusCode::FORBIDDEN,
                    "owner_required",
                    "Only the Nara owner can save direct API provider bindings.",
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
            let direct_api = Arc::clone(&ctx.state.bot.direct_api);
            let data_dir = ctx.data_dir.to_path_buf();
            let raw_cap = raw.to_string();
            let cap_unavail = run_db(ctx.db, move |db| {
                Ok(direct_api.runtime_unavailable(
                    &raw_cap,
                    Some(db),
                    Some(&data_dir),
                    Some(direct_api.keystore()),
                ))
            })
            .await;
            match cap_unavail {
                Ok(Some((capability, reason))) => {
                    return Some(crate::capability::unavailable_response(
                        capability,
                        reason,
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
                Ok(None) => {}
                Err(err) => return Some(db_error_response(err, &b1)),
            }
            let bid = binding_id.to_string();
            let actor = ctx.actor.trim().to_string();
            let direct_api = Arc::clone(&ctx.state.bot.direct_api);
            let data_dir = ctx.data_dir.to_path_buf();
            let res = run_db(ctx.db, move |db| {
                use af_desk_db::direct_api_binding::DirectApiBindingStore;
                let auth = af_desk_db::DeskDb::owner_authorization(&actor)?;
                let checked = db.check_direct_api_binding(&bid, &body)?;
                let canonical_runtime = checked["harness"].as_str().unwrap_or_default();
                let account_id = checked["accountId"].as_str().unwrap_or_default();
                let model = checked["model"].as_str().unwrap_or_default();
                if !direct_api.is_account_ready(
                    db,
                    &data_dir,
                    canonical_runtime,
                    Some(account_id),
                    direct_api.keystore(),
                ) {
                    return Err(af_desk_db::DbError::Conflict {
                        code: "account_unavailable",
                        message: "Direct API account credential is missing or does not match the registered key".to_string(),
                    });
                }
                if let Some(runtime) =
                    crate::direct_api::DirectApiRuntime::from_harness(canonical_runtime)
                    && let Err(err) = direct_api.verified_rates(runtime, model)
                {
                    return Ok(Err(err));
                }
                db.upsert_verified_direct_api_binding(&bid, &body, &auth)
                    .map(Ok)
            })
            .await;
            return Some(match res {
                Ok(Ok(v)) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
                Ok(Err(err)) => {
                    use crate::direct_api::DirectApiErrorDetails as _;
                    json_error_opts(
                        StatusCode::SERVICE_UNAVAILABLE,
                        err.code(),
                        err.message(),
                        ctx.csp_host,
                        ctx.skip_csp,
                    )
                }
                Err(err) => db_error_response(err, &b1),
            });
        }
        return Some(
            handle_installed_binding_write(ctx, binding_id, body, BindingWriteMode::Save).await,
        );
    }

    if let Some(binding_id) = sub
        .strip_prefix("/provider-bindings/")
        .and_then(|rest| rest.strip_suffix("/preview"))
        && *method == Method::POST
    {
        let body = match ctx.parse_json() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        return Some(
            handle_installed_binding_write(ctx, binding_id, body, BindingWriteMode::Preview).await,
        );
    }

    if let Some(wf_rest) = sub.strip_prefix("/workflows/") {
        if let Some(run_id) = wf_rest.strip_suffix("/steps")
            && !run_id.is_empty()
            && !run_id.contains('/')
            && *method == Method::GET
        {
            let rid = run_id.to_string();
            let scope = crate::routes_batch3::request_read_scope(ctx);
            let res = run_db(ctx.db, move |db| {
                if !crate::mobile_project_scope::owner_bot_in_scope(
                    db,
                    &scope,
                    af_desk_db::BotOwned::WorkflowRun,
                    &rid,
                )? {
                    return Err(af_desk_db::DbError::NotFound {
                        code: "workflow_run_not_found",
                        message: format!("Workflow run '{rid}' not found"),
                    });
                }
                db.list_workflow_steps(&rid)
            })
            .await;
            return Some(match res {
                Ok(mut v) => {
                    crate::routes_batch3::bot_workflows::strip_delegation_fields(
                        &mut v,
                        crate::routes_batch3::bot_workflows::include_delegation_from_query(
                            ctx.raw_query,
                        ),
                    );
                    json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => db_error_response(err, &b1),
            });
        }
        if let Some(run_id) = wf_rest.strip_suffix("/cancel")
            && !run_id.is_empty()
            && !run_id.contains('/')
            && *method == Method::POST
        {
            let rid = run_id.to_string();
            let res = run_db(ctx.db, move |db| db.cancel_workflow_run(&rid)).await;
            return Some(match res {
                Ok(run) => {
                    crate::bot_chat_runner::cancel_active_bot_conversation_turns(
                        &ctx.state.bot,
                        &format!("wf-run-{run_id}"),
                    );
                    crate::workflow_runtime::cancel_active_workflow_runs(
                        &ctx.state.bot.workflow_run_cancels,
                        run_id,
                    );
                    let db = Arc::clone(ctx.db);
                    let realtime = Arc::clone(ctx.realtime);
                    let data_dir = ctx.data_dir.to_path_buf();
                    let rid_task = run_id.to_string();
                    if let Err(err) = tokio::spawn(async move {
                        let rid_dels = rid_task.clone();
                        let abort_targets = run_db(&db, move |db| {
                            let active_delegations =
                                db.list_active_workflow_af_delegations_for_run(&rid_dels)?;
                            let mut targets = Vec::with_capacity(active_delegations.len());
                            for rec in active_delegations {
                                let af_run_id = rec
                                    .af_run_id
                                    .as_deref()
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                                    .map(ToString::to_string);
                                let project_path = db
                                    .get_project(&rec.repo_id)
                                    .ok()
                                    .map(|p| PathBuf::from(p.path));
                                targets.push((rec.delegation_id, af_run_id, project_path));
                            }
                            Ok(targets)
                        })
                        .await;
                        match abort_targets {
                            Ok(targets) => {
                                for (delegation_id, maybe_af_run_id, maybe_project_path) in targets
                                {
                                    if let (Some(af_run_id), Some(project_path)) =
                                        (maybe_af_run_id.as_deref(), maybe_project_path.as_deref())
                                        && project_path.is_dir()
                                    {
                                        if let Err(err) = abort_af_delegation_best_effort(
                                            &db,
                                            &realtime,
                                            &data_dir,
                                            project_path,
                                            &delegation_id,
                                            af_run_id,
                                            "workflow_cancelled",
                                        )
                                        .await
                                        {
                                            eprintln!(
                                                "failed to mark af abort pending for workflow={rid_task} delegation={delegation_id}: {err}"
                                            );
                                        }
                                    } else {
                                        let did = delegation_id.clone();
                                        let af_rid = maybe_af_run_id.clone();
                                        let _ = run_db(&db, move |db| {
                                            let mut receipt_obj = db
                                                .get_af_delegation(&did)
                                                .ok()
                                                .and_then(|rec| rec.receipt_json)
                                                .and_then(|v| v.as_object().cloned())
                                                .unwrap_or_default();
                                            receipt_obj.insert(
                                                "verificationPending".to_string(),
                                                Value::Bool(false),
                                            );
                                            receipt_obj.insert(
                                                "terminalStatus".to_string(),
                                                Value::String("cancelled".to_string()),
                                            );
                                            receipt_obj.insert(
                                                "reason".to_string(),
                                                Value::String("workflow_cancelled".to_string()),
                                            );
                                            if let Some(ref rid) = af_rid {
                                                receipt_obj.insert(
                                                    "afRunId".to_string(),
                                                    Value::String(rid.clone()),
                                                );
                                                receipt_obj.insert(
                                                    "afAbort".to_string(),
                                                    Value::String("unknown".to_string()),
                                                );
                                                receipt_obj.insert(
                                                    "afAbortReason".to_string(),
                                                    Value::String(
                                                        "project_path_unavailable".to_string(),
                                                    ),
                                                );
                                            }
                                            let upd = af_desk_db::UpdateAfDelegationStatusInput {
                                                delegation_id: did,
                                                status: af_desk_db::AF_DELEGATION_STATUS_CANCELLED
                                                    .to_string(),
                                                af_run_id: af_rid,
                                                run_done_event_sha256: None,
                                                tamper_verdict_sha256: None,
                                                receipt_json: Some(Value::Object(receipt_obj)),
                                            };
                                            db.update_af_delegation_status(&upd)?;
                                            Ok(())
                                        })
                                        .await;
                                    }
                                }
                            }
                            Err(err) => {
                                eprintln!(
                                    "failed to list active workflow af delegations for cancel {rid_task}: {err}"
                                );
                            }
                        }
                        sync_db_events_and_notify(&db, &realtime).await;
                    })
                    .await
                    {
                        eprintln!("workflow cancel abort task join failed for {run_id}: {err}");
                    }
                    let mut payload = json!({ "workflowRun": run });
                    crate::routes_batch3::bot_workflows::strip_delegation_fields(
                        &mut payload,
                        crate::routes_batch3::bot_workflows::include_delegation_from_query(
                            ctx.raw_query,
                        ),
                    );
                    json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => db_error_response(err, &b1),
            });
        }
        let segs: Vec<&str> = wf_rest.split('/').collect();
        if segs.len() == 4
            && segs[1] == "handoffs"
            && segs[3] == "complete"
            && *method == Method::POST
        {
            return Some(
                crate::routes_batch3::bot_workflows::handle_workflow_handoff_complete(
                    segs[0], segs[2], ctx,
                )
                .await,
            );
        }
    }

    if let Some(blob_id) = sub.strip_prefix("/tool-output/")
        && !blob_id.is_empty()
        && !blob_id.contains('/')
        && *method == Method::GET
    {
        let bid = blob_id.to_string();
        let scope = crate::routes_batch3::request_read_scope(ctx);
        let res = run_db(ctx.db, move |db| {
            let blob = db.get_tool_output_blob(&bid)?;
            if scope.is_restricted() {
                let aliases = crate::features::read_api::registry::Registry::aliases(db)?;
                let owners = crate::mobile_project_scope::ForeignOwners::new(db, &aliases, &scope);
                let visible = match db.tool_output_owner(&bid)? {
                    Some(owner) => !owners.named_in(&owner)?,
                    None => false,
                };
                if !visible {
                    return Err(af_desk_db::DbError::NotFound {
                        code: "blob_not_found",
                        message: format!("No tool output blob {}", bid.trim()),
                    });
                }
            }
            Ok(blob)
        })
        .await;
        return Some(match res {
            Ok(blob) => json_response_opts(StatusCode::OK, &blob, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if let Some(rest) = sub.strip_prefix('/') {
        let mut parts = rest.splitn(2, '/');
        let bot_id = parts.next()?.to_string();
        let tail = parts.next();

        if let Some(t) = tail {
            return handle_bot_subroute(method, bot_id, t, ctx).await;
        }

        if *method == Method::GET {
            let direct_api = Arc::clone(&ctx.state.bot.direct_api);
            let res = run_db(ctx.db, move |db| {
                let mut payload = db.get_bot_detail_payload(&bot_id)?;
                if let Some(obj) = payload.as_object_mut()
                    && let Some(bot) = obj.remove("bot")
                {
                    let bot =
                        crate::bot_write_scope::with_effective_write_scope(db, &direct_api, bot)?;
                    obj.insert(
                        "effectiveWriteScope".to_string(),
                        bot["effectiveWriteScope"].clone(),
                    );
                    obj.insert("bot".to_string(), bot);
                }
                Ok(payload)
            })
            .await;
            return Some(match res {
                Ok(mut payload) => {
                    if let Some(obj) = payload.as_object_mut() {
                        let canonical_id = obj
                            .get("bot")
                            .and_then(|b| b.get("botId"))
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let origin_tpl = obj
                            .get("bot")
                            .and_then(|b| b.get("originTemplateId"))
                            .and_then(Value::as_str)
                            .map(ToString::to_string);
                        let routines = obj
                            .get("routines")
                            .and_then(Value::as_array)
                            .cloned()
                            .unwrap_or_default();
                        let proposal =
                            crate::routes_batch3::bot_templates::build_first_chat_proposal_payload(
                                origin_tpl.as_deref(),
                                &canonical_id,
                                &routines,
                            );
                        obj.insert(
                            "firstChatProposal".to_string(),
                            proposal.unwrap_or(Value::Null),
                        );
                    }
                    json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => db_error_response(err, &b1),
            });
        }
        if *method == Method::PATCH {
            let body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            if body.get("capabilities").is_some_and(|list| !list.is_null())
                && let Err(resp) = check_capability_change_access(ctx)
            {
                return Some(*resp);
            }
            let patch_actor = ctx.actor.to_string();
            let is_owner = crate::http_primitives::is_owner_approval_actor(ctx.actor);
            let direct_api = Arc::clone(&ctx.state.bot.direct_api);
            let res = run_db(ctx.db, move |db| {
                let (updated, halted_rooms) = db.update_bot_with_actor_and_halted_rooms(
                    &bot_id,
                    &body,
                    &patch_actor,
                    is_owner,
                )?;
                let bot =
                    crate::bot_write_scope::with_effective_write_scope(db, &direct_api, updated)?;
                Ok((bot, halted_rooms))
            })
            .await;
            return Some(match res {
                Ok((bot, halted_rooms)) => {
                    for room_id in halted_rooms {
                        cancel_active_room_run(&ctx.state.bot, &room_id);
                    }
                    sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                    json_response_opts(
                        StatusCode::OK,
                        &json!({ "bot": bot }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    )
                }
                Err(err) => db_error_response(err, &b1),
            });
        }
        if *method == Method::DELETE {
            let direct_api = Arc::clone(&ctx.state.bot.direct_api);
            let res = run_db(ctx.db, move |db| {
                let (archived, halted_rooms) = db.archive_bot_and_halted_rooms(&bot_id)?;
                let bot =
                    crate::bot_write_scope::with_effective_write_scope(db, &direct_api, archived)?;
                Ok((bot, halted_rooms))
            })
            .await;
            return Some(match res {
                Ok((bot, halted_rooms)) => {
                    for room_id in halted_rooms {
                        cancel_active_room_run(&ctx.state.bot, &room_id);
                    }
                    sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                    json_response_opts(
                        StatusCode::OK,
                        &json!({ "ok": true, "bot": bot }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    )
                }
                Err(err) => db_error_response(err, &b1),
            });
        }
    }

    None
}

fn check_capability_change_access(
    ctx: &Batch3Context<'_>,
) -> Result<(), Box<Response<Full<Bytes>>>> {
    if crate::http_primitives::is_owner_approval_actor(ctx.actor) {
        return Ok(());
    }
    let unrestricted_phone = ctx
        .bearer_token
        .and_then(|token| ctx.b2.verify_cds_token(token))
        .is_some_and(|session| {
            session.scope == crate::http_primitives::SCOPE_MOBILE_STANDARD
                && session.allowed_project_ids.is_empty()
        });
    if unrestricted_phone {
        return Ok(());
    }
    Err(Box::new(ctx.err(
        StatusCode::FORBIDDEN,
        "forbidden",
        "This session is not permitted to change bot capabilities",
    )))
}

fn memory_patch_field<'v, 'k, T>(
    body: &'v Value,
    key: &'k str,
    read: impl FnOnce(&'v Value) -> Option<T>,
) -> Result<Option<Option<T>>, &'k str> {
    match body.get(key) {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(value) => read(value).map(|read| Some(Some(read))).ok_or(key),
    }
}

async fn resolve_project_for_bot_request(
    ctx: &Batch3Context<'_>,
    pid: String,
) -> Result<(af_desk_db::models::ProjectRecord, String), af_desk_db::migrate::DbError> {
    run_db(ctx.db, move |db| {
        let aliases = Registry::aliases(db)?;
        let mut storage_id = pid;
        aliases.storage_id(&mut storage_id);
        let project = db.get_project(&storage_id)?;
        let mut public_id = project.id.clone();
        aliases.public_id(&mut public_id);
        Ok((project, public_id))
    })
    .await
}

async fn handle_bot_subroute(
    method: &Method,
    bot_id: String,
    tail: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let b1 = ctx.as_batch1();
    let q = parse_query_map(ctx.raw_query);

    if tail == "chat-models" && *method == Method::GET {
        let accounts = run_db(ctx.db, move |db| {
            db.get_bot(&bot_id)?;
            db.list_provider_accounts()
        })
        .await;
        return Some(match accounts {
            Ok(accounts) => ctx.chat_models(&accounts).await,
            Err(err) => db_error_response(err, &b1),
        });
    }

    if tail == "runs" {
        if *method == Method::GET {
            let bid = bot_id.clone();
            let res = run_db(ctx.db, move |db| db.list_bot_runs(&bid)).await;
            return Some(match res {
                Ok(runs) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "botId": bot_id, "runs": runs, "items": runs }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
        if *method == Method::POST {
            let body = match ctx.parse_json_or_empty() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            if body.get("domain").and_then(Value::as_str) == Some("browser_ops") {
                if !ctx
                    .state
                    .live_browser()
                    .is_some_and(|m| m.has_browser_binary())
                {
                    return Some(browser_ops_missing_dependency_response(ctx));
                }
                let bid_browser = bot_id.clone();
                let browser_policy =
                    match run_db(ctx.db, move |db| db.bot_browser_policy(&bid_browser)).await {
                        Ok(p) => p,
                        Err(err) => return Some(db_error_response(err, &b1)),
                    };
                if !browser_policy.has_read_capability {
                    return Some(ctx.err(
                        StatusCode::FORBIDDEN,
                        "browser_read_capability_required",
                        "Bot requires browser.read capability for browser_ops runs",
                    ));
                }
            }
            if let Err(resp) = check_bot_agy_read_only(
                ctx,
                &bot_id,
                None,
                crate::providers::BotTurnContext::Direct,
                &b1,
            )
            .await
            {
                return Some(*resp);
            }
            let prompt_text = body
                .get("prompt")
                .or_else(|| body.get("content"))
                .or_else(|| body.get("message"))
                .and_then(Value::as_str)
                .unwrap_or("");
            if let Some(resp) =
                crate::routes_batch3::bot_genui_skills::handle_pinned_release_skill_turn(
                    crate::routes_batch3::bot_genui_skills::PinnedSkillTurnInput {
                        bot_id: &bot_id,
                        body: &body,
                        content_text: prompt_text,
                        is_runs_route: true,
                        has_explicit_model_selection: false,
                        model_selection: None,
                        effort_override: None,
                        attachment_context: None,
                        uploads: &mut Default::default(),
                    },
                    ctx,
                )
                .await
            {
                return Some(resp);
            }
            let run_host_mode = ctx.host_state.current_mode();
            let run_initiator = af_desk_db::UsageInitiatorKind::from_grant(
                crate::policy_shadow::elevation_grant_for_actor(ctx.actor),
            );
            let res = run_db(ctx.db, move |db| {
                let bot_paused = crate::policy_shadow::is_bot_scope_paused(db, &bot_id);
                if let Err(reason) =
                    crate::policy_shadow::enforce_stop_policy(db, run_host_mode, bot_paused, false)
                {
                    return Err(crate::policy_shadow::stop_deny_db_error(reason));
                }
                db.create_bot_run(&bot_id, &body, run_initiator)
            })
            .await;
            return Some(match res {
                Ok(v) => json_response_opts(
                    StatusCode::CREATED,
                    &json!({
                        "run": v,
                        "runId": v.get("runId").cloned().unwrap_or(Value::Null),
                        "botId": v.get("botId").cloned().unwrap_or(Value::Null),
                        "stepId": v.get("stepId").cloned().unwrap_or(Value::Null),
                        "domain": v.get("domain").cloned().unwrap_or(Value::Null),
                        "state": v.get("state").cloned().unwrap_or(Value::Null),
                        "policyEpoch": v.get("policyEpoch").cloned().unwrap_or(Value::Null),
                        "createdAt": v.get("createdAt").cloned().unwrap_or(Value::Null)
                    }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
    }

    if let Some(rest) = tail.strip_prefix("approvals/")
        && let Some(aid) = rest.strip_suffix("/approve")
        && *method == Method::POST
    {
        let approval_id = aid.trim().to_string();
        let approver_is_owner = crate::http_primitives::is_owner_approval_actor(ctx.actor);
        let actor = if ctx.actor.trim().is_empty() {
            "local-human".to_string()
        } else {
            ctx.actor.to_string()
        };
        let res = run_db(ctx.db, move |db| {
            crate::routes_batch3::bots_document_drafts::guard_doc_draft_direct_approve(
                db,
                &bot_id,
                &approval_id,
                approver_is_owner,
            )?;
            crate::self_improvement::project_improvement::guard_improvement_direct_approve(
                db,
                &bot_id,
                &approval_id,
                approver_is_owner,
            )?;
            if approver_is_owner {
                db.approve_bot_approval_only(&bot_id, &approval_id, &actor)
            } else {
                db.approve_bot_approval_only_unsigned(&bot_id, &approval_id, &actor)
            }
        })
        .await;
        return Some(match res {
            Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
            Err(
                af_desk_db::DbError::Conflict {
                    code: "approval_bot_mismatch",
                    ..
                }
                | af_desk_db::DbError::NotFound {
                    code: "approval_not_found",
                    ..
                },
            ) => ctx.err(
                StatusCode::NOT_FOUND,
                "approval_not_found",
                "Approval not found",
            ),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if let Some(rest) = tail.strip_prefix("approvals/")
        && let Some(aid) = rest.strip_suffix("/execute")
        && *method == Method::POST
    {
        let body = match ctx.parse_json_or_empty() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let (decision, explicit_decision) = match body.get("decision") {
            None => ("approve".to_string(), None),
            Some(Value::String(s)) if matches!(s.as_str(), "approve" | "deny") => {
                (s.clone(), Some(s.clone()))
            }
            Some(_) => {
                return Some(ctx.err(
                    StatusCode::BAD_REQUEST,
                    "invalid_decision",
                    "decision must be 'approve' or 'deny'",
                ));
            }
        };
        let run_id = body
            .get("runId")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let step_id = body
            .get("stepId")
            .or_else(|| body.get("actionId"))
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let channel = body
            .get("channel")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let expected_sha = body
            .get("expectedPayloadSha256")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let expected_epoch = body.get("expectedPolicyEpoch").and_then(Value::as_i64);
        let approval_id = aid.trim().to_string();
        let approver_is_owner = crate::http_primitives::is_owner_approval_actor(ctx.actor);
        let actor = if ctx.actor.trim().is_empty() {
            "local-human".to_string()
        } else {
            ctx.actor.to_string()
        };
        let bid_for_genui = bot_id.clone();
        let aid_for_genui = approval_id.clone();
        let decision_for_genui = decision.clone();
        if let Some(resp) =
            crate::self_improvement::project_improvement::try_handle_improvement_execute(
                crate::self_improvement::project_improvement::ImprovementExecuteRequest {
                    bot_id: &bot_id,
                    approval_id: &approval_id,
                    decision: explicit_decision.as_deref(),
                    run_id: run_id.as_deref(),
                    step_id: step_id.as_deref(),
                    expected_sha: expected_sha.as_deref(),
                    expected_epoch,
                    channel: channel.as_deref(),
                    actor: &actor,
                    approver_is_owner,
                },
                ctx,
            )
            .await
        {
            return Some(resp);
        }
        let doc_draft_rel_for_cleanup = match crate::routes_batch3::bots_document_drafts::try_handle_doc_draft_execute(
            crate::routes_batch3::bots_document_drafts::DocDraftExecuteRequest {
                bot_id: &bot_id,
                approval_id: &approval_id,
                decision: &decision,
                run_id: run_id.as_deref(),
                step_id: step_id.as_deref(),
                expected_sha: expected_sha.as_deref(),
                expected_epoch,
                channel: channel.as_deref(),
                actor: &actor,
                approver_is_owner,
            },
            ctx,
        )
        .await
        {
            crate::routes_batch3::bots_document_drafts::DocDraftExecuteOutcome::NotDocDraft => None,
            crate::routes_batch3::bots_document_drafts::DocDraftExecuteOutcome::Response(resp) => {
                return Some(resp);
            }
            crate::routes_batch3::bots_document_drafts::DocDraftExecuteOutcome::ContinueWithCleanup(rel) => {
                rel
            }
        };
        let res = run_db(ctx.db, move |db| {
            let input = ConsumeBotApprovalInput {
                bot_id: &bot_id,
                approval_id: &approval_id,
                decision: &decision,
                run_id: run_id.as_deref(),
                step_id: step_id.as_deref(),
                expected_payload_sha256: expected_sha.as_deref(),
                expected_policy_epoch: expected_epoch,
                channel: channel.as_deref(),
                actor: &actor,
            };
            if approver_is_owner {
                db.consume_bot_approval_cas(input)
            } else {
                db.consume_bot_approval_cas_unsigned(input)
            }
        })
        .await;
        return Some(match res {
            Ok(mut v) => {
                if let Some(draft_rel) = doc_draft_rel_for_cleanup
                    && matches!(
                        v.get("status").and_then(Value::as_str),
                        Some("denied" | "rejected" | "expired" | "cancelled")
                    )
                {
                    let data_dir_rm = ctx.data_dir.to_path_buf();
                    let _ = tokio::task::spawn_blocking(move || {
                        crate::project_materials::doc_draft_sweep::remove_doc_draft_artifact_best_effort(&data_dir_rm, &draft_rel);
                    })
                    .await;
                }
                crate::project_materials::doc_draft_sweep::sweep_stale_doc_draft_artifacts_request_budget(ctx.db, ctx.data_dir).await;
                if let Err(resp) =
                    crate::routes_batch3::bot_genui_skills::handle_genui_approval_outcome(
                        &bid_for_genui,
                        &aid_for_genui,
                        &decision_for_genui,
                        &mut v,
                        ctx,
                    )
                    .await
                {
                    return Some(*resp);
                }
                json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp)
            }
            Err(
                af_desk_db::DbError::Conflict {
                    code: "approval_bot_mismatch",
                    ..
                }
                | af_desk_db::DbError::NotFound {
                    code: "approval_not_found",
                    ..
                },
            ) => ctx.err(
                StatusCode::NOT_FOUND,
                "approval_not_found",
                "Approval not found",
            ),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if let Some(conv_rest) = tail.strip_prefix("conversations/")
        && let Some(conv_id) = conv_rest.strip_suffix("/stop")
        && !conv_id.is_empty()
        && !conv_id.contains('/')
        && *method == Method::POST
    {
        let bid_check = bot_id.clone();
        let cid_check = conv_id.to_string();
        let owns = match run_db(ctx.db, move |db| {
            db.bot_owns_conversation(&bid_check, &cid_check)
        })
        .await
        {
            Ok(v) => v,
            Err(err) => return Some(db_error_response(err, &b1)),
        };
        if !owns {
            return Some(ctx.err(
                StatusCode::NOT_FOUND,
                "conversation_not_found",
                "Bot conversation not found",
            ));
        }
        let bid_stop = bot_id.clone();
        let cid_stop = conv_id.to_string();
        let stop_err = run_db(ctx.db, move |db| {
            db.stop_open_bot_conversation_turns(&bid_stop, &cid_stop)
        })
        .await
        .err();
        crate::bot_chat_runner::cancel_active_bot_conversation_turns(&ctx.state.bot, conv_id);
        if let Some(err) = stop_err {
            return Some(db_error_response(err, &b1));
        }
        crate::event_hub::sync_db_events_and_notify(ctx.db, ctx.realtime).await;
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "ok": true, "botId": bot_id, "conversationId": conv_id }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if let Some(conv_id) = tail.strip_prefix("conversations/")
        && !conv_id.is_empty()
        && !conv_id.contains('/')
        && *method == Method::DELETE
    {
        let bid = bot_id.clone();
        let cid = conv_id.to_string();
        let cid_cancel = cid.clone();
        let res = run_db(ctx.db, move |db| {
            let bot = db.get_bot(&bid)?;
            let canonical_bot_id = bot["botId"].as_str().unwrap_or(&bid).to_string();
            db.enqueue_bot_conversation_purge(&canonical_bot_id, &cid)?;
            Ok(canonical_bot_id)
        })
        .await;
        if let Ok(canonical_bot_id) = &res {
            crate::bot_chat_runner::cancel_active_bot_conversation_turns(
                &ctx.state.bot,
                &cid_cancel,
            );
            crate::agy_account::remove_private_chat_gemini_dir_for_bot(
                ctx.data_dir,
                canonical_bot_id,
                &cid_cancel,
            );
            sync_db_events_and_notify(ctx.db, ctx.realtime).await;
        }
        return Some(match res {
            Ok(_) => json_response_opts(
                StatusCode::OK,
                &json!({ "ok": true, "botId": bot_id, "conversationId": conv_id, "purgeQueued": true }),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if tail == "document-drafts" && *method == Method::POST {
        return Some(
            crate::routes_batch3::bots_document_drafts::handle_bot_document_draft(&bot_id, ctx)
                .await,
        );
    }

    if tail == "delegate-af" && *method == Method::POST {
        let body = match ctx.parse_json_or_empty() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let bid_lookup = bot_id.clone();
        let bot = match run_db(ctx.db, move |db| db.get_bot(&bid_lookup)).await {
            Ok(b) => b,
            Err(err) => return Some(db_error_response(err, &b1)),
        };
        let canonical_bot_id = bot["botId"].as_str().unwrap_or(&bot_id).to_string();
        let raw_task = body
            .get("task")
            .or_else(|| body.get("prompt"))
            .or_else(|| body.get("message"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty());
        let task_raw = raw_task.map(str::trim);
        let Some(task_str) = task_raw else {
            return Some(ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "task is required for af delegation",
            ));
        };
        let explicit_project_id = body
            .get("projectId")
            .or_else(|| body.get("project"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let bound_project_id = bot
            .get("projectId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let (resolved_project, public_project_id) =
            if let Some(pid) = explicit_project_id.or(bound_project_id) {
                match resolve_project_for_bot_request(ctx, pid).await {
                    Ok((project, public_id)) => (Some(project), Some(public_id)),
                    Err(err) => return Some(db_error_response(err, &b1)),
                }
            } else {
                (None, None)
            };
        let target_paths = match extract_delegation_target_paths(&body) {
            Ok(paths) => paths,
            Err(msg) => return Some(ctx.err(StatusCode::BAD_REQUEST, "invalid_request", msg)),
        };
        if let Some(ref project) = resolved_project
            && let Err((status, code, msg)) =
                check_project_allows_code_delegation(project, target_paths.as_deref())
        {
            return Some(ctx.err(status, code, &msg));
        }
        let conversation_id = body
            .get("conversationId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let title = body
            .get("title")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(redact_card_artifact_text)
            .unwrap_or_else(|| {
                bot["displayName"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("bot-delegation")
                    .to_string()
            });
        let slug = safe_artifact_slug(&title, "bot-delegation");
        let branch_name = safe_branch_name(body.get("branchName").and_then(Value::as_str), &slug);
        let repo_for_policy = resolved_project
            .as_ref()
            .map_or_else(|| "unscoped".to_string(), |p| p.id.clone());
        let project_id_for_policy = resolved_project.as_ref().map(|p| p.id.clone());
        let bid_for_policy = canonical_bot_id.clone();
        let deleg_host_mode = ctx.host_state.current_mode();
        let (stop_res, decision) = match run_db(ctx.db, move |db| {
            let bot_paused = crate::policy_shadow::is_bot_scope_paused(db, &bid_for_policy);
            let project_paused = project_id_for_policy
                .as_deref()
                .is_some_and(|pid| crate::policy_shadow::is_project_scope_paused(db, pid));
            let stop_res = crate::policy_shadow::enforce_stop_policy(
                db,
                deleg_host_mode,
                bot_paused,
                project_paused,
            );
            let decision =
                db.evaluate_af_delegation_policy(&bid_for_policy, &repo_for_policy, false, None)?;
            Ok((stop_res, decision))
        })
        .await
        {
            Ok(pair) => pair,
            Err(err) => return Some(db_error_response(err, &b1)),
        };
        if let Err(reason) = stop_res {
            return Some(crate::policy_shadow::stop_deny_http_response(
                reason,
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        if decision.effect == DecisionEffect::Deny {
            return Some(delegation_policy_denied(
                ctx,
                &canonical_bot_id,
                &decision.reason_code,
            ));
        }
        let bot_state = bot["state"].as_str().unwrap_or("active");
        if bot_state != "active" {
            return Some(ctx.err(
                StatusCode::CONFLICT,
                "bot_not_active",
                &format!("Bot {canonical_bot_id} is not active (state={bot_state})"),
            ));
        }
        if resolved_project.is_none() {
            return Some(ctx.err(
                StatusCode::BAD_REQUEST,
                crate::providers::improvement_scope::PROJECT_REQUIRED_CODE,
                "대상 코드 프로젝트를 먼저 골라 주세요.",
            ));
        }
        let approval_binding = match parse_delegation_approval_binding(
            &body,
            ctx.actor,
            public_project_id.as_deref().unwrap_or(""),
            raw_task.unwrap_or_default(),
        ) {
            Ok(binding) => binding,
            Err(msg) => {
                return Some(ctx.err(StatusCode::BAD_REQUEST, "invalid_request", msg));
            }
        };
        if decision.effect == DecisionEffect::Ask && approval_binding.is_none() {
            return Some(ctx.err(
                StatusCode::CONFLICT,
                "approval_required",
                "An approved af_delegate approval (approvalId, runId, stepId, policyEpoch) is required",
            ));
        }
        let outcome = start_af_delegation(
            ctx.db,
            ctx.realtime,
            ctx.data_dir,
            AfDelegationParams {
                origin: DelegationOrigin::Bot {
                    bot_id: canonical_bot_id,
                    conversation_id,
                },
                project: resolved_project,
                title,
                task: redact_card_artifact_text(task_str),
                branch_name,
                provider: body
                    .get("provider")
                    .and_then(Value::as_str)
                    .map(ToString::to_string),
                composition: body
                    .get("composition")
                    .and_then(Value::as_str)
                    .map(ToString::to_string),
                model: body
                    .get("model")
                    .and_then(Value::as_str)
                    .map(ToString::to_string),
                effort: body
                    .get("effort")
                    .and_then(Value::as_str)
                    .map(ToString::to_string),
                managed: body
                    .get("managed")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                taint: false,
                approval_binding,
                target_paths,
            },
            ctx.state.subscribe_shutdown(),
        )
        .await;
        if let AfDelegationOutcome::Delegated {
            ref project_path, ..
        } = outcome
        {
            ctx.state.notify_af_start(Some(project_path), None);
        }
        if let Some(refusal) = delegation_refusal_response(&outcome, ctx) {
            return Some(refusal);
        }
        let payload = delegation_outcome_to_http_payload(outcome);
        return Some(json_response_opts(
            StatusCode::OK,
            &payload,
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if tail == "messages" {
        if *method == Method::GET {
            let conv_id = q
                .get("conversationId")
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            let has_before = q.contains_key("beforeSeq");
            let has_limit = q.contains_key("limit");
            if has_before || has_limit {
                let before_seq = match q
                    .get("beforeSeq")
                    .map(String::as_str)
                    .filter(|s| !s.is_empty())
                {
                    Some(raw) => match parse_decimal_cursor(raw) {
                        Ok(val) => Some(val),
                        Err(err) => return Some(db_error_response(err, &b1)),
                    },
                    None => None,
                };
                let limit = match parse_history_page_limit(q.get("limit").map(String::as_str)) {
                    Ok(val) => val,
                    Err(err) => return Some(db_error_response(err, &b1)),
                };
                let bid = bot_id.clone();
                let res = run_db(ctx.db, move |db| {
                    db.list_bot_chat_messages_page(&bid, conv_id.as_deref(), before_seq, limit)
                })
                .await;
                return Some(match res {
                    Ok(page) => {
                        json_response_opts(StatusCode::OK, &page, ctx.csp_host, ctx.skip_csp)
                    }
                    Err(err) => db_error_response(err, &b1),
                });
            }
            let bid = bot_id.clone();
            let res = run_db(ctx.db, move |db| {
                db.list_bot_chat_messages_effective(&bid, conv_id.as_deref())
            })
            .await;
            return Some(match res {
                Ok(payload) => {
                    json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => db_error_response(err, &b1),
            });
        }
        if *method == Method::POST {
            let mut raw_body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            if raw_body.get("personalRead").is_some() {
                return Some(crate::personal_connections::chat::execute(ctx, bot_id).await);
            }
            if raw_body.get("personalReplyDraft").is_some() {
                return Some(
                    crate::personal_connections::reply_drafts::handle_chat_message(ctx, bot_id)
                        .await,
                );
            }
            if let Err(e) = crate::personal_connections::chat::interrupt(ctx).await {
                return Some(db_error_response(e, &b1));
            }
            let explicit_project_id = raw_body
                .get("projectId")
                .or_else(|| raw_body.get("linkedProjectId"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            if let Some(pid) = explicit_project_id {
                let (project, _) = match resolve_project_for_bot_request(ctx, pid).await {
                    Ok(pair) => pair,
                    Err(err) => return Some(db_error_response(err, &b1)),
                };
                if let Some(obj) = raw_body.as_object_mut() {
                    obj.insert("projectId".to_string(), json!(project.id));
                }
            }
            let guard_ctx = ctx.as_material_guard();
            let body_project_id = raw_body
                .get("projectId")
                .or_else(|| raw_body.get("linkedProjectId"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            match crate::project_materials::verify_material_ref_for_send(
                &guard_ctx,
                &raw_body,
                crate::project_materials::MaterialSendTarget::BotMessage {
                    bot_id: &bot_id,
                    body_project_id,
                },
            )
            .await
            {
                Ok(Some(verified)) => {
                    if let Err(err) = verified.apply(&mut raw_body) {
                        return Some(db_error_response(err, &b1));
                    }
                }
                Ok(None) => {}
                Err(resp) => return Some(*resp),
            }
            let data_dir_for_att = ctx.data_dir.to_path_buf();
            let bid_lookup = bot_id.clone();
            let explicit_conv_for_att = raw_body
                .get("conversationId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            let (canonical_bid, conv_id_for_att) = match run_db(ctx.db, move |db| {
                let bot = db.get_bot(&bid_lookup)?;
                let canonical = bot["botId"].as_str().unwrap_or(&bid_lookup).to_string();
                let conv = match explicit_conv_for_att {
                    Some(cid) => cid,
                    None => db.resolve_default_bot_conversation_id(&canonical)?,
                };
                Ok((canonical, conv))
            })
            .await
            {
                Ok(pair) => pair,
                Err(err) => return Some(db_error_response(err, &b1)),
            };
            let bid_for_att = canonical_bid.clone();
            let ingest_res = tokio::task::spawn_blocking(move || {
                crate::chat_attachments::stage_bot_uploads(
                    &data_dir_for_att,
                    &bid_for_att,
                    &conv_id_for_att,
                    &raw_body,
                )
            })
            .await;
            let (mut body, mut uploads) = match ingest_res {
                Ok(Ok(pair)) => pair,
                Ok(Err(err)) => return Some(ctx.err(err.status, err.code, &err.message)),
                Err(err) => {
                    return Some(ctx.err(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "internal_error",
                        &err.to_string(),
                    ));
                }
            };
            if let Some(summary) = format_attachments_summary(uploads.files())
                && let Some(obj) = body.as_object_mut()
            {
                let existing = obj
                    .get("content")
                    .or_else(|| obj.get("message"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let combined = if existing.is_empty() {
                    summary
                } else {
                    format!("{existing}\n\n{summary}")
                };
                obj.insert("content".to_string(), Value::String(combined));
            }
            let attachment_context = format_attachments_prompt_block(uploads.files());
            let selection = match ctx.chat_model_selection(&body).await {
                Ok(selection) => selection,
                Err(err) => return Some(db_error_response(err, &b1)),
            };
            if let Some(mode) = body.get("visualDecision") {
                if !crate::http_primitives::is_owner_approval_actor(ctx.actor) {
                    return Some(ctx.err(
                        StatusCode::FORBIDDEN,
                        "owner_required",
                        "Owner required",
                    ));
                }
                let parsed_mode = mode
                    .as_str()
                    .and_then(crate::bot_chat_runner::visual_decision::VisualDecisionMode::parse);
                let supported = parsed_mode.is_some_and(|parsed| {
                    selection.as_ref().is_some_and(|sel| {
                        crate::bot_chat_runner::visual_decision::supports_mode_for_subscription(
                            sel, parsed,
                        )
                    })
                });
                if parsed_mode.is_none() || !matches!(uploads.files(), [image] if image.is_image) {
                    return Some(ctx.err(
                        StatusCode::BAD_REQUEST,
                        "invalid_visual_decision",
                        "Expected a matching decision mode, one image and a supported subscription model",
                    ));
                }
                if !supported {
                    let mode_for_msg = parsed_mode.unwrap_or(
                        crate::bot_chat_runner::visual_decision::VisualDecisionMode::Horizontal,
                    );
                    let excluded = selection.as_ref().and_then(|sel| {
                        crate::providers::SupportedProvider::from_id(&sel.provider).ok()
                    });
                    return Some(ctx.err(
                        StatusCode::BAD_REQUEST,
                        "invalid_visual_decision",
                        &crate::bot_chat_runner::visual_decision::unsupported_model_message_for(
                            Some(ctx.data_dir),
                            mode_for_msg,
                            excluded,
                        ),
                    ));
                }
            }
            let bid_check = bot_id.clone();
            let sel_prov_check = selection.as_ref().map(|s| s.provider.clone());
            let body_check = body.clone();
            let direct_api = Arc::clone(&ctx.state.bot.direct_api);
            let data_dir_check = ctx.data_dir.to_path_buf();
            let is_owner = crate::http_primitives::is_owner_approval_actor(ctx.actor);
            match run_db(ctx.db, move |db| {
                let probe_data = direct_api.probe_snapshot(
                    Some(db),
                    Some(&data_dir_check),
                    Some(direct_api.keystore()),
                );
                let probe = crate::capability::ProbeCtx::default().with_direct_api(probe_data);
                crate::bot_chat_runner::bot_direct_message_provider_rejection_with_probe(
                    db,
                    &bid_check,
                    sel_prov_check.as_deref(),
                    &body_check,
                    &probe,
                    is_owner,
                )
            })
            .await
            {
                Ok(Some(err)) => {
                    return Some(crate::providers::capability_error_response(
                        Some(ctx.data_dir),
                        &err,
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
                Ok(None) => {}
                Err(err) => return Some(db_error_response(err, &b1)),
            }
            let effort_override = if selection.is_none()
                && (body.get("effort").is_some()
                    || body.get("input").and_then(|v| v.get("effort")).is_some())
            {
                let bid_lookup = bot_id.clone();
                let direct_api_effort = Arc::clone(&ctx.state.bot.direct_api);
                let data_dir_effort = ctx.data_dir.to_path_buf();
                let resolved_pair = match run_db(ctx.db, move |db| {
                    let probe_data = direct_api_effort.probe_snapshot(
                        Some(db),
                        Some(&data_dir_effort),
                        Some(direct_api_effort.keystore()),
                    );
                    let probe = crate::capability::ProbeCtx::default().with_direct_api(probe_data);
                    match crate::bot_chat_runner::direct_api_selection_gate_with_probe(
                        db,
                        &bid_lookup,
                        None,
                        &probe,
                    )? {
                        crate::bot_chat_runner::BotSelectionGate::DirectApi(_) => {
                            return Ok(None);
                        }
                        crate::bot_chat_runner::BotSelectionGate::Unavailable(
                            capability,
                            reason,
                        ) => {
                            return Err(crate::bot_chat_runner::direct_api_unavailable_db_error(
                                capability, reason,
                            ));
                        }
                        crate::bot_chat_runner::BotSelectionGate::InstalledConflict
                        | crate::bot_chat_runner::BotSelectionGate::Unchanged => {}
                    }
                    match crate::bot_chat_runner::resolve_bot_provider(db, &bid_lookup) {
                        Ok((provider, model, _)) => Ok(Some((provider, model))),
                        Err(af_desk_db::DbError::Conflict {
                            code: "provider_disabled" | "provider_contract_unsupported",
                            ..
                        }) => Ok(None),
                        Err(err) => Err(err),
                    }
                })
                .await
                {
                    Ok(pair) => pair,
                    Err(err) => return Some(db_error_response(err, &b1)),
                };
                match resolved_pair {
                    Some((bot_provider, bot_model)) => {
                        match ctx.validate_default_turn_effort(
                            &body,
                            &bot_provider,
                            bot_model.as_deref(),
                        ) {
                            Ok(af_desk_db::write_sessions::TurnEffortPatch::Set(effort)) => {
                                Some(effort)
                            }
                            Ok(
                                af_desk_db::write_sessions::TurnEffortPatch::Unchanged
                                | af_desk_db::write_sessions::TurnEffortPatch::Clear,
                            ) => None,
                            Err(err) => return Some(db_error_response(err, &b1)),
                        }
                    }
                    None => None,
                }
            } else {
                None
            };
            let content_text = body
                .get("content")
                .or_else(|| body.get("message"))
                .and_then(Value::as_str)
                .unwrap_or("");
            if let Some(resp) =
                crate::routes_batch3::bot_genui_skills::handle_pinned_release_skill_turn(
                    crate::routes_batch3::bot_genui_skills::PinnedSkillTurnInput {
                        bot_id: &bot_id,
                        body: &body,
                        content_text,
                        is_runs_route: false,
                        has_explicit_model_selection: selection.is_some(),
                        model_selection: selection.clone(),
                        effort_override: effort_override.clone(),
                        attachment_context: attachment_context.clone(),
                        uploads: &mut uploads,
                    },
                    ctx,
                )
                .await
            {
                return Some(resp);
            }
            if let Some(call) = parse_proposed_action(&body) {
                let bid = bot_id.clone();
                let ch = body
                    .get("channel")
                    .and_then(Value::as_str)
                    .map(ToString::to_string);
                let gated = match run_db(ctx.db, move |db| {
                    gate_unbound_proposed_action(db, &bid, &call, ch.as_deref())
                })
                .await
                {
                    Ok(Some(v)) => v,
                    Ok(None) => json!({}),
                    Err(err) => return Some(db_error_response(err, &b1)),
                };
                if gated.get("effect").and_then(Value::as_str) == Some("deny")
                    && gated.get("reasonCode").and_then(Value::as_str)
                        == Some("tool_requires_skill_binding")
                {
                    return Some(ctx.err(
                        StatusCode::FORBIDDEN,
                        "tool_requires_skill_binding",
                        "Reserved host tool requires an active verified skill release binding",
                    ));
                }
            }
            let actor_grant = crate::policy_shadow::elevation_grant_for_actor(ctx.actor);
            let gate_bid = bot_id.clone();
            let gate_body = body.clone();
            let gate_err = match run_db(ctx.db, move |db| {
                let bot = db.get_bot(&gate_bid)?;
                let content_for_skill = gate_body
                    .get("content")
                    .or_else(|| gate_body.get("message"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let requested_skill =
                    match crate::routes_batch3::qa_summary_turn::parse_turn_skill_selection(
                        &gate_body,
                        content_for_skill,
                    ) {
                        Ok(skill) => skill,
                        Err((status, code, msg)) => return Ok(Some((status, code, msg))),
                    };
                let requested_phase = gate_body
                    .get("improvementPhase")
                    .and_then(Value::as_str)
                    .and_then(crate::providers::improvement_scope::ImprovementPhase::parse);
                let project_id = gate_body
                    .get("projectId")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .or_else(|| {
                        bot.get("projectId")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                    });
                let Some(plan) = crate::providers::improvement_scope::resolve_bot_improvement_plan(
                    db,
                    &bot,
                    project_id,
                    &[],
                    requested_skill.as_deref(),
                    crate::bot_chat_runner::tool_profile_for_bot(&bot),
                )?
                else {
                    return Ok(None);
                };
                Ok(plan
                    .blocked_error(plan.is_legacy_v1_pin, requested_phase)
                    .map(|(status, code, msg)| (status, code, msg.to_string())))
            })
            .await
            {
                Ok(err) => err,
                Err(err) => return Some(db_error_response(err, &b1)),
            };
            if let Some((status, code, msg)) = gate_err {
                return Some(ctx.err(status, code, &msg));
            }
            let requester_scope = crate::routes_batch3::request_read_scope(ctx);
            let res = run_db(ctx.db, move |db| {
                let (payload, mut turn) =
                    prepare_direct_chat_turn(db, &bot_id, &body, uploads, actor_grant)?;
                apply_direct_turn_options(
                    turn.as_mut(),
                    selection,
                    effort_override,
                    attachment_context,
                    None,
                );
                if let Some(t) = turn.as_mut() {
                    t.set_requester_project_scope(requester_scope);
                }
                Ok((payload, turn))
            })
            .await;
            return Some(match res {
                Ok((payload, Some(turn))) => {
                    sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                    spawn_bot_chat_turn(
                        BotChatRuntime {
                            db: ctx.db.clone(),
                            state: ctx.state.bot.clone(),
                            realtime: ctx.realtime.clone(),
                            data_dir: ctx.data_dir.to_path_buf(),
                        },
                        turn,
                    );
                    json_response_opts(StatusCode::CREATED, &payload, ctx.csp_host, ctx.skip_csp)
                }
                Ok((payload, None)) => {
                    json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => direct_chat_error(err, ctx),
            });
        }
    }

    if (tail == "dashboard" || tail.starts_with("dashboard/"))
        && let Some(resp) = crate::routes_batch3::bot_dashboard::handle_bot_dashboard_route(
            bot_id.clone(),
            tail,
            method,
            ctx,
        )
        .await
    {
        return Some(resp);
    }

    if tail == "pages" {
        if *method == Method::GET {
            let bid = bot_id.clone();
            let res = run_db(ctx.db, move |db| db.list_bot_pages(&bid)).await;
            return Some(match res {
                Ok(pages) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "botId": bot_id, "pages": pages, "items": pages }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
        if *method == Method::POST {
            let body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let bid_prepare = bot_id.clone();
            let prepared = match run_db(ctx.db, move |db| {
                db.prepare_bot_page_upsert(&bid_prepare, &body)
            })
            .await
            {
                Ok(p) => p,
                Err(err) => return Some(db_error_response(err, &b1)),
            };
            let rel = format!("pages/{}/bundle.json", prepared.page_id);
            let bundle_path = match resolve_contained_path(ctx.data_dir, &rel) {
                Ok(p) => p,
                Err((code, msg)) => {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        code,
                        &msg,
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
            };
            let Some(bundle_dir) = bundle_path.parent() else {
                return Some(json_error_opts(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "page_bundle_write_failed",
                    "Invalid page bundle target directory",
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            };
            if bundle_path.is_dir() {
                return Some(json_error_opts(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "page_bundle_write_failed",
                    "Page bundle target path is a directory",
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
            if let Err(err) = fs::create_dir_all(bundle_dir) {
                return Some(json_error_opts(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "page_bundle_write_failed",
                    &format!("Failed to prepare page bundle directory: {err}"),
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
            let tmp_path = bundle_dir.join(format!(".bundle.{}.tmp", new_uuid()));
            let stage_result = (|| -> std::io::Result<()> {
                use std::io::Write;
                let mut file = fs::File::create_new(&tmp_path)?;
                file.write_all(&prepared.bundle_bytes)?;
                file.sync_all()?;
                Ok(())
            })();
            if let Err(err) = stage_result {
                let _ = fs::remove_file(&tmp_path);
                return Some(json_error_opts(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "page_bundle_write_failed",
                    &format!("Failed to write page bundle: {err}"),
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
            let tmp_for_publish = tmp_path.clone();
            let bundle_for_publish = bundle_path.clone();
            let res = run_db(ctx.db, move |db| {
                db.commit_bot_page_upsert_with_publish(&prepared, move || {
                    fs::rename(&tmp_for_publish, &bundle_for_publish)?;
                    Ok(())
                })
            })
            .await;
            return Some(match res {
                Ok(v) => {
                    if let Some(pid) = v.get("pageId").and_then(Value::as_str)
                        && let Some(exp_ms) = v.get("expiresAt").and_then(Value::as_i64)
                    {
                        let anchor_wall = v
                            .get("updatedAt")
                            .and_then(Value::as_i64)
                            .unwrap_or_else(now_millis);
                        ctx.state
                            .record_page_expiry_anchor(pid, anchor_wall, exp_ms);
                    }
                    sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                    json_response_opts(StatusCode::CREATED, &v, ctx.csp_host, ctx.skip_csp)
                }
                Err(af_desk_db::DbError::Io(err)) => {
                    let _ = fs::remove_file(&tmp_path);
                    json_error_opts(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "page_bundle_write_failed",
                        &format!("Failed to publish page bundle: {err}"),
                        ctx.csp_host,
                        ctx.skip_csp,
                    )
                }
                Err(err) => {
                    let _ = fs::remove_file(&tmp_path);
                    db_error_response(err, &b1)
                }
            });
        }
    }

    if let Some(page_rest) = tail.strip_prefix("pages/") {
        if let Some(page_id) = page_rest.strip_suffix("/bundle")
            && !page_id.is_empty()
            && !page_id.contains('/')
            && *method == Method::GET
        {
            let bid = bot_id.clone();
            let pid = page_id.to_string();
            let res = run_db(ctx.db, move |db| db.get_bot_page(&bid, &pid)).await;
            let page = match res {
                Ok(p) => p,
                Err(err) => return Some(db_error_response(err, &b1)),
            };
            if let Some(revoked_at) = page.get("revokedAt").and_then(Value::as_i64) {
                return Some(json_response_opts(
                    StatusCode::GONE,
                    &json!({
                        "error": {
                            "code": "page_revoked",
                            "message": "Page has been revoked",
                            "revokedAt": revoked_at
                        }
                    }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
            if let Some(expires_at) = page.get("expiresAt").and_then(Value::as_i64)
                && ctx
                    .state
                    .is_page_expired_with_monotonic(page_id, expires_at, now_millis())
            {
                return Some(json_response_opts(
                    StatusCode::GONE,
                    &json!({
                        "error": {
                            "code": "page_expired",
                            "message": "Page has expired",
                            "expiresAt": expires_at
                        }
                    }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
            let bundle_rel = page.get("bundlePath").and_then(Value::as_str).unwrap_or("");
            if bundle_rel.is_empty() {
                return Some(json_error_opts(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "page_bundle_missing",
                    "Page bundle path is missing",
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
            let candidate_rel = format!("{bundle_rel}/bundle.json");
            let bundle_path = match resolve_contained_path(ctx.data_dir, &candidate_rel) {
                Ok(p) => p,
                Err(_) => {
                    return Some(json_error_opts(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "page_bundle_missing",
                        "Page bundle path is outside data directory",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
            };
            let raw_bytes = match fs::read(&bundle_path) {
                Ok(b) => b,
                Err(_) => {
                    return Some(json_error_opts(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "page_bundle_missing",
                        "Persisted page bundle file is missing",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
            };
            let expected_sha = page
                .get("compiledSha256")
                .and_then(Value::as_str)
                .unwrap_or("");
            let observed_sha = sha256_lower_hex(&raw_bytes);
            let bundle = match serde_json::from_slice::<Value>(&raw_bytes) {
                Ok(v) if v.is_object() => v,
                _ => {
                    return Some(json_error_opts(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "page_bundle_corrupt",
                        "Persisted page bundle is not valid JSON",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
            };
            let page = if !expected_sha.is_empty() && observed_sha == expected_sha {
                if bundle.get("pageId") != page.get("pageId")
                    || bundle.get("title") != page.get("title")
                    || bundle.get("sourceKind") != page.get("sourceKind")
                {
                    return Some(json_error_opts(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "page_bundle_integrity_mismatch",
                        "Persisted page bundle metadata does not match database record",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
                page
            } else {
                let is_v1 = page.get("compilerVersion").and_then(Value::as_str) == Some("v1");
                let page_bot_id = page.get("botId").and_then(Value::as_str).unwrap_or("");
                let page_pid = page.get("pageId").and_then(Value::as_str).unwrap_or("");
                let page_title = page.get("title").and_then(Value::as_str).unwrap_or("");
                let page_kind = page.get("sourceKind").and_then(Value::as_str).unwrap_or("");
                let legacy_sha =
                    legacy_bot_page_metadata_sha256(page_bot_id, page_pid, page_title, page_kind);
                let is_legacy_meta_row = is_v1
                    && expected_sha == legacy_sha
                    && page.get("sourceSha256").and_then(Value::as_str)
                        == Some(legacy_sha.as_str())
                    && page.get("dataSnapshotSha256").and_then(Value::as_str)
                        == Some(legacy_sha.as_str())
                    && page.get("assetsSha256").and_then(Value::as_str)
                        == Some(legacy_sha.as_str())
                    && page.get("styleSha256").and_then(Value::as_str) == Some(legacy_sha.as_str());
                if !is_legacy_meta_row
                    || !validate_stored_bot_page_bundle_for_legacy_upgrade(
                        &bundle, page_pid, page_title, page_kind,
                    )
                {
                    return Some(json_error_opts(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "page_bundle_integrity_mismatch",
                        "Persisted page bundle digest does not match metadata",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
                let upgraded_hashes =
                    compute_bot_page_hashes_from_stored_bundle(&raw_bytes, &bundle, None);
                let bid_up = page_bot_id.to_string();
                let pid_up = page_pid.to_string();
                let upgraded_page = match run_db(ctx.db, move |db| {
                    db.backfill_legacy_bot_page_hashes(
                        &bid_up,
                        &pid_up,
                        &legacy_sha,
                        &upgraded_hashes,
                    )
                })
                .await
                {
                    Ok(p) => p,
                    Err(err) => return Some(db_error_response(err, &b1)),
                };
                if upgraded_page.get("compiledSha256").and_then(Value::as_str)
                    != Some(observed_sha.as_str())
                {
                    return Some(json_error_opts(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "page_bundle_integrity_mismatch",
                        "Persisted page bundle changed during legacy hash upgrade",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
                upgraded_page
            };
            let mut response_body = json!({ "page": page, "bundle": bundle });
            if bundle.get("sourceKind").and_then(Value::as_str) == Some("html_subset") {
                let raw_html = bundle
                    .get("content")
                    .or_else(|| bundle.get("htmlSource"))
                    .or_else(|| bundle.get("html"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let preview = crate::html_preview::build_html_result_preview(raw_html);
                response_body["htmlPreview"] = serde_json::to_value(preview).unwrap_or(Value::Null);
            }
            return Some(with_sandboxed_artifact_headers(json_response_opts(
                StatusCode::OK,
                &response_body,
                ctx.csp_host,
                ctx.skip_csp,
            )));
        }
        if let Some(page_id) = page_rest.strip_suffix("/revoke")
            && !page_id.is_empty()
            && !page_id.contains('/')
            && *method == Method::POST
        {
            let pid = page_id.to_string();
            let res = run_db(ctx.db, move |db| db.revoke_bot_page(&bot_id, &pid)).await;
            return Some(match res {
                Ok(v) => {
                    sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                    json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => db_error_response(err, &b1),
            });
        }
    }

    if tail == "worktrees" && *method == Method::GET {
        let bid = bot_id.clone();
        let res = run_db(ctx.db, move |db| db.list_bot_worktrees(&bid)).await;
        return Some(match res {
            Ok(worktrees) => json_response_opts(
                StatusCode::OK,
                &json!({ "botId": bot_id, "worktrees": worktrees, "items": worktrees }),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if let Some(wt_rest) = tail.strip_prefix("worktrees/")
        && let Some(wt_id) = wt_rest.strip_suffix("/force-delete")
        && !wt_id.is_empty()
        && !wt_id.contains('/')
        && *method == Method::POST
    {
        let wid = wt_id.to_string();
        let res = run_db(ctx.db, move |db| {
            db.force_delete_bot_worktree(&bot_id, &wid)
        })
        .await;
        return Some(match res {
            Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if tail == "direct-api-budget" && matches!(*method, Method::GET | Method::PUT) {
        if !crate::http_primitives::is_owner_approval_actor(ctx.actor) {
            return Some(json_no_store_response(json_error_opts(
                StatusCode::FORBIDDEN,
                "owner_required",
                "Only the Nara owner can manage direct API budgets.",
                ctx.csp_host,
                ctx.skip_csp,
            )));
        }
        if *method == Method::GET {
            let bid = bot_id.clone();
            let res = run_db(ctx.db, move |db| {
                af_desk_db::DirectApiCallLedger::direct_api_budget(db, &bid)
            })
            .await;
            return Some(json_no_store_response(match res {
                Ok(snapshot) => json_response_opts(
                    StatusCode::OK,
                    &direct_api_budget_json(&snapshot),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            }));
        }
        let body = match ctx.parse_json() {
            Ok(v) => v,
            Err(r) => return Some(json_no_store_response(*r)),
        };
        let (cap_micro_usd, active, expected_revision) = match parse_direct_api_budget_put(&body) {
            Ok(parsed) => parsed,
            Err(msg) => {
                return Some(json_no_store_response(ctx.err(
                    StatusCode::BAD_REQUEST,
                    af_desk_db::DIRECT_API_INVALID_BUDGET,
                    msg,
                )));
            }
        };
        let bid = bot_id.clone();
        let res = run_db(ctx.db, move |db| {
            af_desk_db::DirectApiCallLedger::set_direct_api_budget(
                db,
                &bid,
                cap_micro_usd,
                active,
                expected_revision,
            )
        })
        .await;
        return Some(json_no_store_response(match res {
            Ok(snapshot) => json_response_opts(
                StatusCode::OK,
                &direct_api_budget_json(&snapshot),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Err(err) => db_error_response(err, &b1),
        }));
    }

    if tail == "binding" && matches!(*method, Method::PUT | Method::POST) {
        return Some(handle_binding_switch(ctx, bot_id, BindingWriteMode::Save).await);
    }
    if tail == "binding/preview" && *method == Method::POST {
        return Some(handle_binding_switch(ctx, bot_id, BindingWriteMode::Preview).await);
    }

    if tail == "memory" {
        if *method == Method::GET {
            let include_inactive = q
                .get("includeInactive")
                .is_some_and(|v| v == "1" || v == "true");
            let as_pack = q.get("pack").is_some_and(|v| v == "1" || v == "true");
            let token_cap = q.get("tokenCap").and_then(|v| v.parse::<i64>().ok());
            let scope_filter = q
                .get("scopeRef")
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty());
            let bid = bot_id.clone();
            if as_pack {
                let data_dir = ctx.data_dir.to_path_buf();
                let res = run_db(ctx.db, move |db| {
                    let allowed = scope_filter.map(|s| {
                        let mut set = std::collections::HashSet::new();
                        set.insert(s);
                        set
                    });
                    let prior_units = load_bot_memory_pack_prior_units(&data_dir, db, &bid)?;
                    db.build_bot_memory_pack_scoped(
                        &bid,
                        None,
                        token_cap,
                        allowed.as_ref(),
                        &prior_units,
                    )
                })
                .await;
                return Some(match res {
                    Ok(pack) => {
                        json_response_opts(StatusCode::OK, &pack, ctx.csp_host, ctx.skip_csp)
                    }
                    Err(err) => db_error_response(err, &b1),
                });
            }
            let res = run_db(ctx.db, move |db| {
                let _ = db.get_bot(&bid)?;
                db.list_bot_memory_notes(&bid, include_inactive)
            })
            .await;
            return Some(match res {
                Ok(notes) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "botId": bot_id, "notes": notes, "items": notes }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
        if *method == Method::POST {
            let body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let note_id = body
                .get("noteId")
                .and_then(Value::as_str)
                .map(ToString::to_string)
                .unwrap_or_else(new_uuid);
            let title = body
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let note_body = body
                .get("body")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let pinned = body.get("pinned").and_then(Value::as_bool).unwrap_or(false);
            let priority = body.get("priority").and_then(Value::as_i64).unwrap_or(0);
            let expires_at = body.get("expiresAt").and_then(Value::as_i64);
            let source_ref = body
                .get("sourceRef")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            let scope_ref = body
                .get("scopeRef")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            let res = run_db(ctx.db, move |db| {
                db.append_bot_memory_note_with_source(
                    AppendMemoryNoteInput {
                        bot_id: &bot_id,
                        note_id: &note_id,
                        title: &title,
                        body: &note_body,
                        pinned,
                        priority,
                        expires_at,
                        scope_ref: scope_ref.as_deref(),
                    },
                    source_ref.as_deref(),
                )
            })
            .await;
            return Some(match res {
                Ok(v) => json_response_opts(StatusCode::CREATED, &v, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            });
        }
    }

    if tail == "memory/pack" && *method == Method::GET {
        let token_cap = q.get("tokenCap").and_then(|v| v.parse::<i64>().ok());
        let scope_filter = q
            .get("scopeRef")
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());
        let bid = bot_id.clone();
        let data_dir = ctx.data_dir.to_path_buf();
        let res = run_db(ctx.db, move |db| {
            let allowed = scope_filter.map(|s| {
                let mut set = std::collections::HashSet::new();
                set.insert(s);
                set
            });
            let prior_units = load_bot_memory_pack_prior_units(&data_dir, db, &bid)?;
            db.build_bot_memory_pack_scoped(&bid, None, token_cap, allowed.as_ref(), &prior_units)
        })
        .await;
        return Some(match res {
            Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if tail == "memory/propose" && *method == Method::POST {
        let body = match ctx.parse_json() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let note_id = body
            .get("noteId")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let source_run_id = body
            .get("sourceRunId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let title = body
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let note_body = body
            .get("body")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let source_taint = body.get("sourceTaint").and_then(Value::as_i64).unwrap_or(0);
        let source_ref = body
            .get("sourceRef")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let scope_ref = body
            .get("scopeRef")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let res = run_db(ctx.db, move |db| {
            db.propose_bot_memory_note(ProposeMemoryNoteInput {
                bot_id: &bot_id,
                note_id: note_id.as_deref(),
                source_run_id: &source_run_id,
                title: &title,
                body: &note_body,
                source_taint,
                source_ref: source_ref.as_deref(),
                scope_ref: scope_ref.as_deref(),
            })
        })
        .await;
        return Some(match res {
            Ok(v) => json_response_opts(StatusCode::CREATED, &v, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if tail == "memory/expire" && *method == Method::POST {
        let body = match ctx.parse_json_or_empty() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let now_ms = body.get("nowMs").and_then(Value::as_i64);
        let res = run_db(ctx.db, move |db| {
            db.expire_bot_memory_notes(&bot_id, now_ms)
        })
        .await;
        return Some(match res {
            Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if let Some(mem_rest) = tail.strip_prefix("memory/") {
        if let Some(note_id) = mem_rest.strip_suffix("/approve")
            && !note_id.is_empty()
            && !note_id.contains('/')
            && *method == Method::POST
        {
            let body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let nid = note_id.to_string();
            let expected_rev = body.get("expectedRev").and_then(Value::as_i64).unwrap_or(0);
            let expected_sha = body
                .get("expectedBodySha256")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let edited_title = body
                .get("editedTitle")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            let edited_body = body
                .get("editedBody")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            let pinned = body.get("pinned").and_then(Value::as_bool).unwrap_or(false);
            let priority = body.get("priority").and_then(Value::as_i64).unwrap_or(0);
            let scope_ref = body
                .get("scopeRef")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            let res = run_db(ctx.db, move |db| {
                db.approve_bot_memory_proposal(ApproveMemoryProposalInput {
                    bot_id: &bot_id,
                    note_id: &nid,
                    expected_rev,
                    expected_body_sha256: &expected_sha,
                    edited_title: edited_title.as_deref(),
                    edited_body: edited_body.as_deref(),
                    pinned,
                    priority,
                    scope_ref: scope_ref.as_deref(),
                })
            })
            .await;
            return Some(match res {
                Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            });
        }
        if !mem_rest.is_empty() && !mem_rest.contains('/') {
            let nid = mem_rest.to_string();
            if *method == Method::PATCH {
                let body = match ctx.parse_json() {
                    Ok(v) => v,
                    Err(r) => return Some(*r),
                };
                let expected_rev = body.get("expectedRev").and_then(Value::as_i64).unwrap_or(0);
                let title = body
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let note_body = body
                    .get("body")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let fields = (|| {
                    Ok::<_, &str>((
                        memory_patch_field(&body, "pinned", Value::as_bool)?,
                        memory_patch_field(&body, "priority", Value::as_i64)?,
                        memory_patch_field(&body, "expiresAt", Value::as_i64)?,
                        memory_patch_field(&body, "sourceRef", Value::as_str)?,
                        memory_patch_field(&body, "scopeRef", Value::as_str)?,
                    ))
                })();
                let (pinned, priority, expires_at, source_ref, scope_ref) = match fields {
                    Ok(fields) => fields,
                    Err(key) => {
                        return Some(ctx.err(
                            StatusCode::BAD_REQUEST,
                            "invalid_request",
                            &format!("{key} has the wrong type"),
                        ));
                    }
                };
                let source_ref = source_ref.map(|v| v.map(ToString::to_string));
                let scope_ref = scope_ref.map(|v| v.map(ToString::to_string));
                let res = run_db(ctx.db, move |db| {
                    db.patch_bot_memory_note(UpdateMemoryNotePatch {
                        bot_id: &bot_id,
                        note_id: &nid,
                        expected_rev,
                        title: &title,
                        body: &note_body,
                        pinned: pinned.map(Option::unwrap_or_default),
                        priority: priority.map(Option::unwrap_or_default),
                        expires_at,
                        source_ref: source_ref.as_ref().map(Option::as_deref),
                        scope_ref: scope_ref.as_ref().map(Option::as_deref),
                    })
                })
                .await;
                return Some(match res {
                    Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
                    Err(err) => db_error_response(err, &b1),
                });
            }
            if *method == Method::DELETE {
                let body = match ctx.parse_json_or_empty() {
                    Ok(v) => v,
                    Err(r) => return Some(*r),
                };
                let expected_rev = q
                    .get("expectedRev")
                    .and_then(|v| v.parse::<i64>().ok())
                    .or_else(|| body.get("expectedRev").and_then(Value::as_i64))
                    .unwrap_or(0);
                let res = run_db(ctx.db, move |db| {
                    db.forget_bot_memory_note(&bot_id, &nid, expected_rev)
                })
                .await;
                return Some(match res {
                    Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
                    Err(err) => db_error_response(err, &b1),
                });
            }
        }
    }

    if tail == "tools/evaluate" && *method == Method::POST {
        let body = match ctx.parse_json() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let req = match parse_evaluate_tool_request(body) {
            Ok(parsed) => parsed,
            Err((code, message)) => {
                return Some(json_error_opts(
                    StatusCode::BAD_REQUEST,
                    code,
                    &message,
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
        };
        let res = run_db(ctx.db, move |db| {
            db.evaluate_and_gate_bot_tool_action_with_schema(
                ProposeBotToolInput {
                    bot_id: &bot_id,
                    run_id: req.run_id.as_deref(),
                    step_id: req.step_id.as_deref(),
                    turn_key: &req.turn_key,
                    slot: req.slot,
                    tool_name: &req.tool_name,
                    caller_action_class: req.caller_action_class.map(ActionClass::as_str),
                    caller_reversible: req.caller_reversible,
                    route: req.route,
                    target: req.target,
                    args: &req.args,
                    schema_sha256: req.schema_sha256.as_deref(),
                    tool_manifest_sha256: req.tool_manifest_sha256.as_deref(),
                    credential_id: req.credential_id.as_deref(),
                    amount: req.amount,
                    tainted: req.tainted,
                    in_room_handoff: req.in_room_handoff,
                    registered_tools: &[],
                    known_recipients: &[],
                    scoped_write_external_targets: &[],
                    allowed_repos: &[],
                    credential_grants: &[],
                    chain_authority_ceiling: None,
                    channel: req.channel.as_deref(),
                    skill_binding: None,
                },
                req.input_schema.as_ref(),
            )
        })
        .await;
        return Some(match res {
            Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if tail == "tools/intents" && *method == Method::GET {
        let bid = bot_id.clone();
        let res = run_db(ctx.db, move |db| {
            let _ = db.get_bot(&bid)?;
            db.list_bot_tool_intents(&bid)
        })
        .await;
        return Some(match res {
            Ok(intents) => json_response_opts(
                StatusCode::OK,
                &json!({ "botId": bot_id, "intents": intents }),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if tail == "tools/receipts" && *method == Method::POST {
        let body = match ctx.parse_json() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let call_id = body
            .get("callId")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let turn_key = body
            .get("turnKey")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let slot = body.get("slot").and_then(Value::as_i64);
        let expected_payload = body
            .get("expectedPayloadSha256")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let outcome = body
            .get("outcome")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let result_sha = body
            .get("resultSha256")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let result_ref = body
            .get("resultRef")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let ext_ref = body
            .get("externalEffectRef")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let res = run_db(ctx.db, move |db| {
            db.record_bot_tool_receipt(RecordToolReceiptInput {
                call_id: call_id.as_deref(),
                bot_id: &bot_id,
                turn_key: turn_key.as_deref(),
                slot,
                expected_payload_sha256: expected_payload.as_deref(),
                outcome: &outcome,
                result_sha256: &result_sha,
                result_ref: result_ref.as_deref(),
                external_effect_ref: ext_ref.as_deref(),
            })
        })
        .await;
        return Some(match res {
            Ok(v) => {
                let status = if v.get("idempotent").and_then(Value::as_bool) == Some(true) {
                    StatusCode::OK
                } else {
                    StatusCode::CREATED
                };
                json_response_opts(status, &v, ctx.csp_host, ctx.skip_csp)
            }
            Err(err) => db_error_response(err, &b1),
        });
    }

    if let Some(call_id) = tail.strip_prefix("tools/receipts/")
        && !call_id.is_empty()
        && !call_id.contains('/')
        && *method == Method::GET
    {
        let cid = call_id.to_string();
        let bid = bot_id.clone();
        let scope = crate::routes_batch3::request_read_scope(ctx);
        let res = run_db(ctx.db, move |db| {
            let _ = db.get_bot(&bid)?;
            if !crate::mobile_project_scope::owner_bot_in_scope(
                db,
                &scope,
                af_desk_db::BotOwned::ToolCall,
                &cid,
            )? {
                return Err(af_desk_db::DbError::NotFound {
                    code: "tool_receipt_not_found",
                    message: format!("Tool receipt not found for callId {cid}"),
                });
            }
            db.get_bot_tool_receipt(&cid)
        })
        .await;
        return Some(match res {
            Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if let Some(run_rest) = tail.strip_prefix("runs/")
        && let Some(run_id) = run_rest.strip_suffix("/events/verify")
        && !run_id.is_empty()
        && !run_id.contains('/')
        && *method == Method::GET
    {
        let rid = run_id.to_string();
        let bid = bot_id.clone();
        let scope = crate::routes_batch3::request_read_scope(ctx);
        let res = run_db(ctx.db, move |db| {
            let _ = db.get_bot(&bid)?;
            if !crate::mobile_project_scope::owner_bot_in_scope(
                db,
                &scope,
                af_desk_db::BotOwned::Run,
                &rid,
            )? {
                return Err(af_desk_db::DbError::NotFound {
                    code: "bot_run_not_found",
                    message: format!("Bot run {rid} not found"),
                });
            }
            db.verify_bot_run_event_chain(&rid)
        })
        .await;
        return Some(match res {
            Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if tail == "skills" {
        if *method == Method::GET {
            let bid = bot_id.clone();
            let res = run_db(ctx.db, move |db| db.list_bot_skills(&bid)).await;
            return Some(match res {
                Ok(skills) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "botId": bot_id, "skills": skills, "items": skills }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
        if *method == Method::POST {
            if !crate::http_primitives::is_owner_approval_actor(ctx.actor) {
                return Some(ctx.err(
                    StatusCode::FORBIDDEN,
                    "owner_approval_required",
                    "Only a desktop owner or ssh-attach session may swap pinned bot skills.",
                ));
            }
            let body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let skill_id = body
                .get("skillId")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let git_commit = body
                .get("gitCommit")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let tree_sha = body
                .get("treeSha256")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let name = body
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or(&skill_id)
                .to_string();
            let description = body
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let triggers: Vec<String> = body
                .get("triggers")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(ToString::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let allowed_tools: Vec<String> = body
                .get("allowedTools")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(ToString::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let version = body
                .get("version")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            let manifest = body.get("manifest").cloned().unwrap_or_else(|| json!([]));
            let instructions_bytes = body
                .get("instructionsBytes")
                .and_then(Value::as_i64)
                .unwrap_or(1);
            let origin = body
                .get("origin")
                .and_then(Value::as_str)
                .unwrap_or("owner")
                .to_string();
            let res = run_db(ctx.db, move |db| {
                db.pin_bot_skill(PinBotSkillInput {
                    bot_id: &bot_id,
                    skill_id: &skill_id,
                    git_commit: &git_commit,
                    tree_sha256: &tree_sha,
                    name: &name,
                    description: &description,
                    triggers: &triggers,
                    allowed_tools: &allowed_tools,
                    version: version.as_deref(),
                    manifest: &manifest,
                    instructions_bytes,
                    origin: &origin,
                })
            })
            .await;
            return Some(match res {
                Ok(v) => json_response_opts(StatusCode::CREATED, &v, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            });
        }
    }

    if tail == "skills/install-release" && *method == Method::POST {
        if !crate::http_primitives::is_owner_approval_actor(ctx.actor) {
            return Some(ctx.err(
                StatusCode::FORBIDDEN,
                "owner_approval_required",
                "Only a desktop owner or ssh-attach session may install or swap pinned bot skill releases.",
            ));
        }
        let body = match ctx.parse_json() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let release_id = body
            .get("id")
            .or_else(|| body.get("skillId"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let version = body
            .get("version")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let expected_tree_sha256 = body
            .get("expectedTreeSha256")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let (Some(rid), Some(ver), Some(tree)) = (release_id, version, expected_tree_sha256) else {
            return Some(ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "id, version, and expectedTreeSha256 are required",
            ));
        };
        let (_, canon_root) = match desk_storage_root(ctx) {
            Ok(pair) => pair,
            Err((status, code, msg)) => return Some(ctx.err(status, code, &msg)),
        };
        let bots_root = canon_root.join("bots");
        let res = run_db(ctx.db, move |db| {
            db.install_bot_skill_release(&bot_id, &bots_root, &rid, &ver, &tree)
        })
        .await;
        return Some(match res {
            Ok(v) => json_response_opts(StatusCode::CREATED, &v, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if tail == "capabilities" {
        if *method == Method::GET {
            let bid = bot_id.clone();
            let res = run_db(ctx.db, move |db| db.list_bot_capabilities(&bid)).await;
            return Some(match res {
                Ok(caps) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "botId": bot_id, "capabilities": caps }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
        if matches!(*method, Method::PUT | Method::POST) {
            if let Err(resp) = check_capability_change_access(ctx) {
                return Some(*resp);
            }
            let body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let capability = body
                .get("capability")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            let scope = body.get("scope").cloned().unwrap_or_else(|| json!({}));
            let Some(cap) = capability else {
                return Some(ctx.err(
                    StatusCode::BAD_REQUEST,
                    "invalid_capability",
                    "capability is required",
                ));
            };
            let res = run_db(ctx.db, move |db| {
                db.upsert_bot_capability(&bot_id, &cap, &scope)
            })
            .await;
            return Some(match res {
                Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
                Err(err) => db_error_response(err, &b1),
            });
        }
    }

    if let Some(cap_name) = tail.strip_prefix("capabilities/")
        && !cap_name.is_empty()
        && !cap_name.contains('/')
        && *method == Method::DELETE
    {
        if let Err(resp) = check_capability_change_access(ctx) {
            return Some(*resp);
        }
        let cap = cap_name.to_string();
        let res = run_db(ctx.db, move |db| db.delete_bot_capability(&bot_id, &cap)).await;
        return Some(match res {
            Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if tail == "skills/promotion-sources" && *method == Method::POST {
        let body = match ctx.parse_json() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let staging_id = body
            .get("stagingId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let step_ids: Vec<String> = body
            .get("stepIds")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(ToString::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let res = run_db(ctx.db, move |db| {
            let refs: Vec<&str> = step_ids.iter().map(String::as_str).collect();
            db.record_bot_skill_promotion_sources(&bot_id, &staging_id, &refs)
        })
        .await;
        return Some(match res {
            Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if tail == "playbooks" && *method == Method::GET {
        let bid = bot_id.clone();
        let res = run_db(ctx.db, move |db| db.list_bot_playbooks(&bid)).await;
        return Some(match res {
            Ok(playbooks) => json_response_opts(
                StatusCode::OK,
                &json!({ "botId": bot_id, "playbooks": playbooks, "items": playbooks }),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if tail == "route-steps" {
        if *method == Method::GET {
            let routine_key = q.get("routineKey").cloned();
            let bid = bot_id.clone();
            let res = run_db(ctx.db, move |db| {
                let _ = db.get_bot(&bid)?;
                db.list_bot_route_steps(&bid)
            })
            .await;
            return Some(match res {
                Ok(steps) => {
                    let filtered: Vec<Value> = match routine_key.as_deref() {
                        Some(rk) => steps
                            .into_iter()
                            .filter(|s| s.get("routineKey").and_then(Value::as_str) == Some(rk))
                            .collect(),
                        None => steps,
                    };
                    json_response_opts(
                        StatusCode::OK,
                        &json!({ "botId": bot_id, "steps": filtered, "items": filtered }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    )
                }
                Err(err) => db_error_response(err, &b1),
            });
        }
        if *method == Method::PUT {
            let body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let routine_key = body
                .get("routineKey")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let steps = match body.get("steps").and_then(Value::as_array) {
                Some(arr) => arr.clone(),
                None => match body.as_array() {
                    Some(arr) => arr.clone(),
                    None => {
                        return Some(ctx.err(
                            StatusCode::BAD_REQUEST,
                            "invalid_route_steps",
                            "steps array is required",
                        ));
                    }
                },
            };
            let bid = bot_id.clone();
            let rk_resp = routine_key.clone();
            let res = run_db(ctx.db, move |db| {
                db.replace_bot_route_steps(&bid, &routine_key, &steps)
            })
            .await;
            return Some(match res {
                Ok(updated) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "botId": bot_id, "routineKey": rk_resp, "steps": updated }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
    }

    if tail == "workflows" || tail.starts_with("workflows/") {
        return crate::routes_batch3::bot_workflows::handle_bot_workflows_subroute(
            method, &bot_id, tail, ctx,
        )
        .await;
    }

    if tail == "library" && *method == Method::GET {
        let bid = bot_id.clone();
        let res = run_db(ctx.db, move |db| {
            let mut entries = collect_library_entries_for_bot(db, &bid)?;
            sort_and_cap_library_entries(&mut entries);
            Ok(entries)
        })
        .await;
        return Some(match res {
            Ok(entries) => {
                let total = entries.len();
                json_response_opts(
                    StatusCode::OK,
                    &json!({ "botId": bot_id, "entries": entries, "items": entries, "total": total }),
                    ctx.csp_host,
                    ctx.skip_csp,
                )
            }
            Err(err) => db_error_response(err, &b1),
        });
    }

    if let Some(resp) =
        crate::routes_batch3::bot_result_checklists::handle_bot_result_checklist_route(
            bot_id.clone(),
            tail,
            method,
            ctx,
        )
        .await
    {
        return Some(resp);
    }

    if let Some(resp) = crate::bot_knowledge_folder::handle_bot_knowledge_folder_route(
        bot_id.clone(),
        tail,
        method,
        ctx,
    )
    .await
    {
        return Some(resp);
    }

    if let Some(resp) = crate::routes_batch3::bot_genui_skills::handle_bot_genui_route(
        bot_id.clone(),
        tail,
        method,
        ctx,
    )
    .await
    {
        return Some(resp);
    }

    if tail == "routines" {
        if *method == Method::GET {
            let bid = bot_id.clone();
            let res = run_db(ctx.db, move |db| db.list_bot_routines(&bid)).await;
            return Some(match res {
                Ok(routines) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "botId": bot_id, "routines": routines }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
        if *method == Method::POST {
            let body = match ctx.parse_json_or_empty() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            if af_desk_db::write_bots::routine_body_has_precheck_keys(&body)
                && !crate::http_primitives::is_owner_approval_actor(ctx.actor)
            {
                return Some(crate::http_primitives::with_no_store(json_error_opts(
                    StatusCode::FORBIDDEN,
                    "owner_required",
                    "Only the owner can configure routine precheck commands.",
                    ctx.csp_host,
                    ctx.skip_csp,
                )));
            }
            let bid = bot_id.clone();
            let direct_api = Arc::clone(&ctx.state.bot.direct_api);
            let data_dir = ctx.data_dir.to_path_buf();
            let is_owner = crate::http_primitives::is_owner_approval_actor(ctx.actor);
            let res = run_db(ctx.db, move |db| {
                let probe_data = direct_api.probe_snapshot(
                    Some(db),
                    Some(&data_dir),
                    Some(direct_api.keystore()),
                );
                let probe = crate::capability::ProbeCtx::default().with_direct_api(probe_data);
                if let Some(err) = crate::bot_chat_runner::bot_turn_provider_rejection_with_probe(
                    db,
                    &bid,
                    None,
                    crate::providers::BotTurnContext::Routine,
                    None,
                    &probe,
                    is_owner,
                )? {
                    return Err(agy_ro_conflict(&err));
                }
                crate::timezone::validate_routine_timezone_input(&body)?;
                db.create_bot_routine(&bid, &body)
            })
            .await;
            return Some(match res {
                Ok(routine) => {
                    crate::event_hub::sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                    json_response_opts(
                        StatusCode::CREATED,
                        &json!({ "routine": routine, "routineId": routine.get("routineId").cloned().unwrap_or(Value::Null), "botId": bot_id }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    )
                }
                Err(af_desk_db::DbError::Conflict { code, message })
                    if code == crate::providers::CAPABILITY_UNAVAILABLE_CODE =>
                {
                    crate::providers::agy_read_only_unavailable_response_with_message(
                        Some(ctx.data_dir),
                        &message,
                        ctx.csp_host,
                        ctx.skip_csp,
                    )
                }
                Err(err) => db_error_response(err, &b1),
            });
        }
    }

    if let Some(routine_rest) = tail.strip_prefix("routines/") {
        if let Some(raw_routine_id) = routine_rest.strip_suffix("/run")
            && !raw_routine_id.is_empty()
            && !raw_routine_id.contains('/')
            && *method == Method::POST
        {
            let routine_id = match decode_routine_path_id(raw_routine_id) {
                Ok(id) => id,
                Err(msg) => {
                    return Some(ctx.err(StatusCode::BAD_REQUEST, "invalid_routine_id", msg));
                }
            };
            let body = match ctx.parse_json_or_empty() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let run_opts = match crate::schedule::parse_routine_run_request(&body) {
                Ok(opts) => opts,
                Err((code, msg)) => return Some(ctx.err(StatusCode::BAD_REQUEST, code, &msg)),
            };
            if run_opts.dry_run {
                let res = crate::schedule::preview_bot_routine_dry_run(
                    ctx.db,
                    bot_id,
                    routine_id,
                    run_opts.prompt_override,
                    run_opts.tz_offset_minutes,
                )
                .await;
                return Some(match res {
                    Ok(preview) => {
                        json_response_opts(StatusCode::OK, &preview, ctx.csp_host, ctx.skip_csp)
                    }
                    Err(err) => db_error_response(err, &b1),
                });
            }
            if let Err(resp) = check_bot_agy_read_only(
                ctx,
                &bot_id,
                None,
                crate::providers::BotTurnContext::Routine,
                &b1,
            )
            .await
            {
                return Some(*resp);
            }
            let runtime = BotChatRuntime {
                db: Arc::clone(ctx.db),
                state: Arc::clone(&ctx.state.bot),
                realtime: Arc::clone(ctx.realtime),
                data_dir: ctx.data_dir.to_path_buf(),
            };
            let res = crate::schedule::dispatch_bot_routine_run(
                runtime,
                bot_id,
                routine_id,
                run_opts.prompt_override,
                af_desk_db::UsageInitiatorKind::from_grant(
                    crate::policy_shadow::elevation_grant_for_actor(ctx.actor),
                ),
            )
            .await;
            return Some(match res {
                Ok(run) => {
                    json_response_opts(StatusCode::CREATED, &run, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => db_error_response(err, &b1),
            });
        }
        if !routine_rest.is_empty() && !routine_rest.contains('/') {
            let rid = match decode_routine_path_id(routine_rest) {
                Ok(id) => id,
                Err(msg) => {
                    return Some(ctx.err(StatusCode::BAD_REQUEST, "invalid_routine_id", msg));
                }
            };
            if *method == Method::PATCH {
                let body = match ctx.parse_json() {
                    Ok(v) => v,
                    Err(r) => return Some(*r),
                };
                if af_desk_db::write_bots::routine_body_has_precheck_keys(&body)
                    && !crate::http_primitives::is_owner_approval_actor(ctx.actor)
                {
                    return Some(crate::http_primitives::with_no_store(json_error_opts(
                        StatusCode::FORBIDDEN,
                        "owner_required",
                        "Only the owner can configure routine precheck commands.",
                        ctx.csp_host,
                        ctx.skip_csp,
                    )));
                }
                let bid = bot_id.clone();
                let rid_for_resp = rid.clone();
                let res = run_db(ctx.db, move |db| {
                    let touches_tz = body.get("timezone").is_some_and(|v| !v.is_null());
                    let patch_rule = match body.as_object() {
                        Some(obj) => crate::timezone::parse_timezone_rule_field(obj).map_err(
                            |(code, message)| af_desk_db::DbError::InvalidInput { code, message },
                        )?,
                        None => None,
                    };
                    let switches_to_local = patch_rule
                        == Some(af_desk_db::workflow_routine_webhook::TIMEZONE_RULE_LOCAL);
                    if touches_tz || switches_to_local {
                        let existing_meta = db
                            .list_bot_routines(&bid)?
                            .into_iter()
                            .find(|r| {
                                let r_id = r.get("routineId").and_then(Value::as_str);
                                let scoped = if rid.starts_with(&format!("{bid}:")) {
                                    rid.clone()
                                } else {
                                    format!("{bid}:{rid}")
                                };
                                r_id == Some(rid.as_str()) || r_id == Some(scoped.as_str())
                            })
                            .and_then(|r| r.get("meta").cloned());
                        if let Some(meta) = existing_meta {
                            let effective_rule = patch_rule.unwrap_or_else(|| {
                                af_desk_db::workflow_routine_webhook::resolve_routine_timezone_rule(
                                    &meta,
                                )
                            });
                            if effective_rule
                                == af_desk_db::workflow_routine_webhook::TIMEZONE_RULE_LOCAL
                            {
                                let tz_val = body
                                    .get("timezone")
                                    .filter(|v| !v.is_null())
                                    .or_else(|| meta.get("timezone"));
                                crate::timezone::validate_local_timezone_value(tz_val).map_err(
                                    |(code, message)| af_desk_db::DbError::InvalidInput {
                                        code,
                                        message,
                                    },
                                )?;
                            }
                        }
                    }
                    db.patch_bot_routine(&bid, &rid, &body)
                })
                .await;
                return Some(match res {
                    Ok(routine) => {
                        crate::event_hub::sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                        let resp_routine_id = routine
                            .get("routineId")
                            .and_then(Value::as_str)
                            .unwrap_or(&rid_for_resp)
                            .to_string();
                        let resp_paused = routine
                            .get("paused")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        let resp_state = routine
                            .get("state")
                            .and_then(Value::as_str)
                            .unwrap_or(if resp_paused { "paused" } else { "enabled" })
                            .to_string();
                        json_response_opts(
                            StatusCode::OK,
                            &json!({
                                "routine": routine,
                                "routineId": resp_routine_id,
                                "botId": bot_id,
                                "paused": resp_paused,
                                "state": resp_state,
                            }),
                            ctx.csp_host,
                            ctx.skip_csp,
                        )
                    }
                    Err(err) => db_error_response(err, &b1),
                });
            }
            if *method == Method::DELETE {
                let res = run_db(ctx.db, move |db| db.delete_bot_routine(&bot_id, &rid)).await;
                return Some(match res {
                    Ok(v) => {
                        crate::event_hub::sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                        json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp)
                    }
                    Err(err) => db_error_response(err, &b1),
                });
            }
        }
    }

    if tail.starts_with("browser/")
        && let Some(resp) =
            crate::features::browser_live::bots_routes::handle(method, &bot_id, tail, ctx).await
    {
        return Some(resp);
    }

    if tail == "turns/prepare" && *method == Method::POST {
        let body = match ctx.parse_json_or_empty() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let res = run_db(ctx.db, move |db| {
            db.prepare_bot_turn_context(&bot_id, &body)
        })
        .await;
        return Some(match res {
            Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if tail == "turns/contexts" && *method == Method::GET {
        let turn_key = q
            .get("turnKey")
            .or_else(|| q.get("turn_key"))
            .filter(|s| !s.is_empty())
            .cloned();
        let bid = bot_id.clone();
        let res = run_db(ctx.db, move |db| {
            db.list_bot_turn_contexts(&bid, turn_key.as_deref())
        })
        .await;
        return Some(match res {
            Ok(contexts) => json_response_opts(
                StatusCode::OK,
                &json!({ "botId": bot_id, "contexts": contexts, "items": contexts }),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if tail == "turns/validate-generation" && *method == Method::POST {
        let body = match ctx.parse_json() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let binding_generation = body
            .get("bindingGeneration")
            .or_else(|| body.get("binding_generation"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let policy_epoch = body
            .get("policyEpoch")
            .or_else(|| body.get("policy_epoch"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let in_flight_call_id = body
            .get("inFlightCallId")
            .or_else(|| body.get("in_flight_call_id"))
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let res = run_db(ctx.db, move |db| {
            db.validate_turn_observation_generation(
                &bot_id,
                binding_generation,
                policy_epoch,
                in_flight_call_id.as_deref(),
            )
        })
        .await;
        return Some(match res {
            Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if tail == "skills/detect-candidates" && *method == Method::POST {
        let body = match ctx.parse_json_or_empty() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let min_distinct_runs = match body
            .get("minDistinctRuns")
            .or_else(|| body.get("min_distinct_runs"))
        {
            None | Some(Value::Null) => 0usize,
            Some(v) => {
                let Some(n) = v.as_u64().and_then(|n| usize::try_from(n).ok()) else {
                    return Some(ctx.err(
                        StatusCode::BAD_REQUEST,
                        "invalid_min_distinct_runs",
                        "minDistinctRuns must be a non-negative integer",
                    ));
                };
                n
            }
        };
        let bid = bot_id.clone();
        let res = run_db(ctx.db, move |db| {
            db.detect_skill_promotion_candidates(&bid, min_distinct_runs)
        })
        .await;
        return Some(match res {
            Ok(candidates) => json_response_opts(
                StatusCode::OK,
                &json!({ "botId": bot_id, "candidates": candidates, "items": candidates }),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if tail == "skills/promote" && *method == Method::POST {
        if !crate::http_primitives::is_owner_approval_actor(ctx.actor) {
            return Some(ctx.err(
                StatusCode::FORBIDDEN,
                "owner_approval_required",
                "Only a desktop owner or ssh-attach session may promote staged bot skills.",
            ));
        }
        let body = match ctx.parse_json() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let res = run_db(ctx.db, move |db| {
            db.promote_staged_bot_skill(&bot_id, &body)
        })
        .await;
        return Some(match res {
            Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if tail == "skills/activate" && *method == Method::POST {
        let is_owner = crate::http_primitives::is_owner_approval_actor(ctx.actor);
        let is_mobile_standard = ctx.actor == crate::http_primitives::SCOPE_MOBILE_STANDARD;
        if !is_owner && !is_mobile_standard {
            return Some(ctx.err(
                StatusCode::FORBIDDEN,
                "forbidden",
                "Only a desktop owner, ssh-attach, or mobile:standard session may activate bot skills.",
            ));
        }
        let body = match ctx.parse_json() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let Some(skill_id) = body
            .get("skillId")
            .or_else(|| body.get("skill_id"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
        else {
            return Some(ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_skill_id",
                "skillId is required",
            ));
        };
        let run_id = match body.get("runId").or_else(|| body.get("run_id")) {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => {
                let trimmed = s.trim();
                if trimmed.is_empty() {
                    return Some(ctx.err(
                        StatusCode::BAD_REQUEST,
                        "invalid_run_id",
                        "runId must be a non-empty string",
                    ));
                }
                Some(trimmed.to_string())
            }
            Some(_) => {
                return Some(ctx.err(
                    StatusCode::BAD_REQUEST,
                    "invalid_run_id",
                    "runId must be a string",
                ));
            }
        };
        let script_approval_id = body
            .get("scriptApprovalId")
            .or_else(|| body.get("script_approval_id"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let scope = skill_script_approvals::list_scope(ctx);
        let data_dir = ctx.db.data_dir().unwrap_or(ctx.data_dir).to_path_buf();
        let res = run_db(ctx.db, move |db| {
            let in_scope = skill_script_approvals::scripts_in_scope(db, scope, &bot_id)?;
            db.activate_bot_skill_for_session(
                &af_desk_db::bot_home_skills::ActivateBotSkillForSessionInput {
                    data_dir: &data_dir,
                    bot_id: &bot_id,
                    skill_id: &skill_id,
                    run_id: run_id.as_deref(),
                    script_approval_id: script_approval_id.as_deref(),
                    scripts_in_scope: in_scope,
                },
            )
        })
        .await;
        return Some(match res {
            Ok(activation) => skill_script_approvals::activation_response(activation, ctx).await,
            Err(af_desk_db::DbError::Io(_))
            | Err(af_desk_db::DbError::Sqlite(_))
            | Err(af_desk_db::DbError::Json(_)) => ctx.err(
                StatusCode::INTERNAL_SERVER_ERROR,
                "database_error",
                "Failed to activate skill",
            ),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if tail == "home/materialize" && *method == Method::POST {
        let body = match ctx.parse_json_or_empty() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let (lex_root, canon_root) = match desk_storage_root(ctx) {
            Ok(pair) => pair,
            Err((status, code, msg)) => return Some(ctx.err(status, code, &msg)),
        };
        let bots_base = lex_root.join("bots");
        let canon_bots_base = canon_root.join("bots");
        if let Err((status, code, msg)) = check_existing_dir_no_symlink(&canon_bots_base) {
            return Some(ctx.err(status, code, &msg));
        }

        let bots_root = match body.get("botsRoot").or_else(|| body.get("bots_root")) {
            None | Some(Value::Null) => canon_bots_base.clone(),
            Some(Value::String(raw)) => match resolve_strict_dir_under(
                &bots_base,
                &canon_bots_base,
                raw.trim(),
                "invalid_bots_root",
                true,
                false,
            ) {
                Ok(p) => p,
                Err((status, code, msg)) => return Some(ctx.err(status, code, &msg)),
            },
            Some(_) => {
                return Some(ctx.err(
                    StatusCode::BAD_REQUEST,
                    "invalid_bots_root",
                    "botsRoot must be a string",
                ));
            }
        };

        let session_dir = match body.get("sessionDir").or_else(|| body.get("session_dir")) {
            None | Some(Value::Null) => None,
            Some(Value::String(raw)) => {
                match resolve_strict_dir_under(
                    &lex_root,
                    &canon_root,
                    raw.trim(),
                    "invalid_session_dir",
                    false,
                    false,
                ) {
                    Ok(p) => {
                        if p == bots_root
                            || p.starts_with(&bots_root)
                            || p.starts_with(&canon_bots_base)
                        {
                            return Some(ctx.err(
                                StatusCode::FORBIDDEN,
                                "path_escape",
                                "sessionDir cannot reside under botsRoot",
                            ));
                        }
                        Some(p)
                    }
                    Err((status, code, msg)) => return Some(ctx.err(status, code, &msg)),
                }
            }
            Some(_) => {
                return Some(ctx.err(
                    StatusCode::BAD_REQUEST,
                    "invalid_session_dir",
                    "sessionDir must be a string",
                ));
            }
        };

        let mut approved_skill_sources = BTreeMap::new();
        match body
            .get("approvedSkillSources")
            .or_else(|| body.get("approved_skill_sources"))
        {
            None | Some(Value::Null) => {}
            Some(Value::Object(map)) => {
                for (skill_id, path_val) in map {
                    let Some(raw_path) = path_val.as_str().map(str::trim) else {
                        return Some(ctx.err(
                            StatusCode::BAD_REQUEST,
                            "invalid_approved_skill_sources",
                            "approvedSkillSources entries must be strings",
                        ));
                    };
                    let resolved = match resolve_strict_dir_under(
                        &lex_root,
                        &canon_root,
                        raw_path,
                        "invalid_approved_skill_sources",
                        false,
                        true,
                    ) {
                        Ok(p) => p,
                        Err((status, code, msg)) => return Some(ctx.err(status, code, &msg)),
                    };
                    approved_skill_sources.insert(skill_id.clone(), resolved);
                }
            }
            Some(_) => {
                return Some(ctx.err(
                    StatusCode::BAD_REQUEST,
                    "invalid_approved_skill_sources",
                    "approvedSkillSources must be an object",
                ));
            }
        }

        let _exclusive = ctx.state.storage_gate.lock_exclusive().await;
        let res = run_db(ctx.db, move |db| {
            db.materialize_bot_home_views(
                &bot_id,
                &bots_root,
                session_dir.as_deref(),
                &approved_skill_sources,
            )
        })
        .await;
        return Some(match res {
            Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if tail == "integrations" && *method == Method::GET {
        let bid = bot_id.clone();
        let data_dir = ctx.data_dir.to_path_buf();
        let res = run_db(ctx.db, move |db| {
            db.list_bot_integrations(&bid, Some(&data_dir))
        })
        .await;
        return Some(match res {
            Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if *method == Method::POST && tail == "onboarding/first-chat/accept" {
        return Some(
            crate::routes_batch3::bot_backups_onboarding::handle_accept_first_chat_onboarding(
                bot_id, ctx, &b1,
            )
            .await,
        );
    }

    if *method == Method::POST && tail == "mcp-connectors" {
        return Some(
            crate::routes_batch3::bot_backups_onboarding::handle_register_bot_mcp_connector(
                bot_id, ctx, &b1,
            )
            .await,
        );
    }

    None
}

fn decode_routine_path_id(raw: &str) -> Result<String, &'static str> {
    let decoded = crate::auth::decode_uri_component_strict(raw.as_bytes())
        .map_err(|_| "Invalid percent-encoding in routine id")?;
    if decoded.trim().is_empty()
        || decoded.contains('/')
        || decoded.contains('\\')
        || decoded.contains('\0')
        || decoded == "."
        || decoded.contains("..")
    {
        return Err("Invalid routine id");
    }
    Ok(decoded)
}

fn load_bot_memory_pack_prior_units(
    data_dir: &Path,
    db: &af_desk_db::DeskDb,
    bot_id: &str,
) -> Result<Vec<af_desk_db::memory_scope::PriorInstructionUnit>, af_desk_db::DbError> {
    let bot = db.get_bot(bot_id)?;
    let canonical_id = bot["botId"].as_str().unwrap_or(bot_id);
    let project_id = bot
        .get("projectId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let project_dir = db.resolve_bot_project_dir(canonical_id)?;
    let include_response_style = db.get_bot_tone_file(canonical_id)?.is_none();
    let shared = crate::providers::EffectiveInstructions::load_for_bot_project(
        data_dir,
        project_dir.as_deref(),
        project_id,
        &crate::agent_instructions::RepoInstructionFiles::Omitted,
        include_response_style,
    );
    let mut deduper = af_desk_db::memory_scope::StructuredMemoryDeduper::new(shared.prior_units());
    if let Some(raw_inst) = db.get_bot_effective_instructions_md(canonical_id)? {
        let _ = deduper.dedup_instruction_document(
            &raw_inst,
            af_desk_db::memory_scope::MemorySourceKind::BotInstructions,
            af_desk_db::memory_scope::MemorySubject::Bot(canonical_id.to_string()),
            None,
        );
    }
    Ok(deduper.prior_units().to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::IngressMode;
    use crate::batch2_state::Batch2State;
    use crate::config::HostMode;
    use crate::event_hub::Batch4State;
    use crate::model_discovery::ModelDiscoveryCache;
    use crate::routes_batch3::Batch3State;
    use crate::routes_wave0::HostRuntimeState;
    use af_desk_db::DeskDb;
    use http_body_util::BodyExt;

    fn migrations_dir() -> PathBuf {
        af_desk_db::test_support::migrations_dir()
    }

    #[test]
    fn parse_evaluate_tool_request_accepts_valid_documented_shapes() {
        let parsed = parse_evaluate_tool_request(json!({
            "tool": "list_bots",
            "turnKey": "tk-1",
            "slot": 0,
            "actionClass": "read_local",
            "reversible": true,
            "route": "host",
            "target": { "kind": "app", "value": "com.apple.Safari" },
            "args": {},
            "amount": { "currency": "USD", "minor": 250 },
            "tainted": false
        }))
        .expect("valid request");
        assert_eq!(parsed.tool_name, "list_bots");
        assert_eq!(parsed.route, ToolRoute::Host);
        assert_eq!(parsed.target.kind, TargetKind::App);
        assert_eq!(parsed.target.value, "com.apple.Safari");
        assert_eq!(
            parsed.amount,
            Some(ActionAmount {
                currency: *b"USD",
                minor: 250
            })
        );

        let via_tool_name = parse_evaluate_tool_request(json!({
            "toolName": "list_bots",
            "args": { "idx": 1 }
        }))
        .expect("toolName alias");
        assert_eq!(via_tool_name.tool_name, "list_bots");
        assert_eq!(via_tool_name.turn_key, "turn-default");
        assert_eq!(via_tool_name.slot, 0);
        assert_eq!(via_tool_name.route, ToolRoute::Host);
        assert_eq!(via_tool_name.target.kind, TargetKind::Path);
        assert_eq!(via_tool_name.target.value, "workspace");
    }

    #[test]
    fn parse_evaluate_tool_request_rejects_unknown_fields_and_invalid_enums() {
        let unknown_top = parse_evaluate_tool_request(json!({
            "tool": "list_bots",
            "unknownField": true
        }))
        .err()
        .expect("unknown field rejected");
        assert_eq!(unknown_top.0, "invalid_tool_evaluate_request");

        let bad_route = parse_evaluate_tool_request(json!({
            "tool": "list_bots",
            "route": "rogue_route"
        }))
        .err()
        .expect("invalid route rejected");
        assert_eq!(bad_route.0, "invalid_tool_evaluate_request");

        let bad_target_kind = parse_evaluate_tool_request(json!({
            "tool": "list_bots",
            "target": { "kind": "unknown_kind", "value": "x" }
        }))
        .err()
        .expect("invalid target.kind rejected");
        assert_eq!(bad_target_kind.0, "invalid_tool_evaluate_request");

        let unknown_target_field = parse_evaluate_tool_request(json!({
            "tool": "list_bots",
            "target": { "kind": "path", "value": "x", "extra": 1 }
        }))
        .err()
        .expect("unknown target field rejected");
        assert_eq!(unknown_target_field.0, "invalid_tool_evaluate_request");

        let bad_amount_currency = parse_evaluate_tool_request(json!({
            "tool": "list_bots",
            "amount": { "currency": "US", "minor": 100 }
        }))
        .err()
        .expect("bad currency rejected");
        assert_eq!(bad_amount_currency.0, "invalid_amount");

        let bad_amount_minor = parse_evaluate_tool_request(json!({
            "tool": "list_bots",
            "amount": { "currency": "USD", "minor": -5 }
        }))
        .err()
        .expect("negative minor rejected");
        assert_eq!(bad_amount_minor.0, "invalid_tool_evaluate_request");

        let bad_action_class = parse_evaluate_tool_request(json!({
            "tool": "list_bots",
            "actionClass": "not_a_class"
        }))
        .err()
        .expect("invalid actionClass rejected");
        assert_eq!(bad_action_class.0, "invalid_tool_evaluate_request");

        let missing_tool = parse_evaluate_tool_request(json!({ "args": {} }))
            .err()
            .expect("missing tool rejected");
        assert_eq!(missing_tool.0, "invalid_tool_name");

        let conflicting_tool = parse_evaluate_tool_request(json!({
            "tool": "list_bots",
            "toolName": "other_tool"
        }))
        .err()
        .expect("conflicting tool rejected");
        assert_eq!(conflicting_tool.0, "invalid_tool_name");

        let negative_slot = parse_evaluate_tool_request(json!({
            "tool": "list_bots",
            "slot": -1
        }))
        .err()
        .expect("negative slot rejected");
        assert_eq!(negative_slot.0, "invalid_tool_slot");

        let empty_target_value = parse_evaluate_tool_request(json!({
            "tool": "list_bots",
            "target": { "kind": "path", "value": "   " }
        }))
        .err()
        .expect("empty target.value rejected");
        assert_eq!(empty_target_value.0, "invalid_target");
    }

    #[tokio::test]
    async fn tools_evaluate_route_returns_400_on_strict_dto_and_schema_errors() {
        let db = Arc::new(DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db"));
        db.create_bot(&json!({
            "botId": "bot-dto",
            "slug": "bot-dto",
            "displayName": "DTO Bot",
            "kind": "specialist",
            "role": "ops",
            "autonomyLevel": 2
        }))
        .expect("create bot");

        let model_discovery = ModelDiscoveryCache::new(None);
        let b2 = Arc::new(Batch2State::default());
        let b3 = Arc::new(Batch3State::default());
        let b4 = Arc::new(Batch4State::default());
        let host_state = HostRuntimeState::new(HostMode::Normal);
        let ingress = IngressMode::Local;
        let data_dir = std::env::temp_dir();

        let call_eval = |payload: Value| {
            let body = serde_json::to_vec(&payload).expect("serialize");
            let db = Arc::clone(&db);
            let b2 = Arc::clone(&b2);
            let b3 = Arc::clone(&b3);
            let b4 = Arc::clone(&b4);
            let host_state = &host_state;
            let model_discovery = &model_discovery;
            let ingress = &ingress;
            let data_dir = data_dir.clone();
            async move {
                let ctx = Batch3Context {
                    model_discovery,
                    db: &db,
                    b2: &b2,
                    state: &b3,
                    realtime: &b4,
                    data_dir: &data_dir,
                    host_state,
                    ingress_mode: ingress,
                    actor: "owner",
                    install_token: "tok",
                    version: "0.1.0",
                    port: 0,
                    csp_host: None,
                    skip_csp: true,
                    bearer_token: None,
                    raw_query: None,
                    body: &body,
                };
                let resp = handle(&Method::POST, "/bots/bot-dto/tools/evaluate", &ctx)
                    .await
                    .expect("route matched");
                let status = resp.status();
                let bytes = resp.into_body().collect().await.expect("body").to_bytes();
                let parsed: Value = serde_json::from_slice(&bytes).expect("json body");
                (status, parsed)
            }
        };

        let (st_unknown, body_unknown) = call_eval(json!({
            "tool": "list_bots",
            "extraField": 123
        }))
        .await;
        assert_eq!(st_unknown, StatusCode::BAD_REQUEST);
        assert_eq!(
            body_unknown["error"]["code"],
            "invalid_tool_evaluate_request"
        );

        let (st_route, body_route) = call_eval(json!({
            "tool": "list_bots",
            "route": "not_a_route"
        }))
        .await;
        assert_eq!(st_route, StatusCode::BAD_REQUEST);
        assert_eq!(body_route["error"]["code"], "invalid_tool_evaluate_request");

        let (st_kind, body_kind) = call_eval(json!({
            "tool": "list_bots",
            "target": { "kind": "not_a_kind", "value": "x" }
        }))
        .await;
        assert_eq!(st_kind, StatusCode::BAD_REQUEST);
        assert_eq!(body_kind["error"]["code"], "invalid_tool_evaluate_request");

        let (st_amount, body_amount) = call_eval(json!({
            "tool": "list_bots",
            "amount": { "currency": "123", "minor": 10 }
        }))
        .await;
        assert_eq!(st_amount, StatusCode::BAD_REQUEST);
        assert_eq!(body_amount["error"]["code"], "invalid_amount");

        let (st_schema, body_schema) = call_eval(json!({
            "tool": "list_bots",
            "inputSchema": {
                "type": "object",
                "required": ["limit"],
                "properties": { "limit": { "type": "integer", "minimum": 1, "maximum": 50 } },
                "additionalProperties": false
            },
            "args": { "limit": 999 }
        }))
        .await;
        assert_eq!(st_schema, StatusCode::BAD_REQUEST);
        assert_eq!(body_schema["error"]["code"], "invalid_args");

        let (st_ok, body_ok) = call_eval(json!({
            "tool": "list_bots",
            "turnKey": "tk-valid-1",
            "slot": 0,
            "route": "host",
            "target": { "kind": "path", "value": "bots" },
            "args": {}
        }))
        .await;
        assert_eq!(st_ok, StatusCode::OK);
        assert_eq!(body_ok["effect"], "allow");
    }

    #[tokio::test]
    async fn approvals_approve_route_enables_strict_once_consumption() {
        let db = Arc::new(DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db"));
        db.create_bot(&json!({
            "botId": "bot-apr",
            "slug": "bot-apr",
            "displayName": "Approval Bot",
            "kind": "specialist",
            "role": "ops",
            "autonomyLevel": 2
        }))
        .expect("create bot");

        let gate = db
            .evaluate_and_gate_bot_tool_action(ProposeBotToolInput {
                bot_id: "bot-apr",
                run_id: None,
                step_id: None,
                turn_key: "tk-apr-route",
                slot: 0,
                tool_name: "computer_click",
                caller_action_class: Some("write_scoped"),
                caller_reversible: Some(true),
                route: ToolRoute::Host,
                target: ActionTarget {
                    kind: TargetKind::App,
                    value: "com.apple.Safari".to_string(),
                    url_sha256: None,
                    element_sha256: None,
                },
                args: &json!({ "bundleId": "com.apple.Safari", "x": 10, "y": 20 }),
                schema_sha256: None,
                tool_manifest_sha256: None,
                credential_id: None,
                amount: None,
                tainted: false,
                in_room_handoff: None,
                registered_tools: &[],
                known_recipients: &[],
                scoped_write_external_targets: &[],
                allowed_repos: &[],
                credential_grants: &[],
                chain_authority_ceiling: None,
                channel: Some("desktop"),
                skill_binding: None,
            })
            .expect("create pending approval");
        let approval_id = gate["approvalId"].as_str().expect("approvalId").to_string();
        let payload_sha = gate["payloadSha256"]
            .as_str()
            .expect("payloadSha256")
            .to_string();
        let policy_epoch = gate["policyEpoch"].as_i64().expect("policyEpoch");
        let action_class = gate["actionClass"]
            .as_str()
            .expect("actionClass")
            .to_string();

        assert!(
            db.consume_approved_bot_approval_once(
                "bot-apr",
                &approval_id,
                &action_class,
                &payload_sha,
                policy_epoch,
                "bot-runtime",
            )
            .is_err()
        );

        let model_discovery = ModelDiscoveryCache::new(None);
        let b2 = Arc::new(Batch2State::default());
        let b3 = Arc::new(Batch3State::default());
        let b4 = Arc::new(Batch4State::default());
        let host_state = HostRuntimeState::new(HostMode::Normal);
        let ingress = IngressMode::Local;
        let data_dir = std::env::temp_dir();
        let ctx = Batch3Context {
            model_discovery: &model_discovery,
            db: &db,
            b2: &b2,
            state: &b3,
            realtime: &b4,
            data_dir: &data_dir,
            host_state: &host_state,
            ingress_mode: &ingress,
            actor: "desktop_owner:local-human",
            install_token: "tok",
            version: "0.1.0",
            port: 0,
            csp_host: None,
            skip_csp: true,
            bearer_token: None,
            raw_query: None,
            body: b"{}",
        };
        let path = format!("/bots/bot-apr/approvals/{approval_id}/approve");
        let resp = handle(&Method::POST, &path, &ctx)
            .await
            .expect("approve route matched");
        assert_eq!(resp.status(), StatusCode::OK);
        let bytes = resp.into_body().collect().await.expect("body").to_bytes();
        let body: Value = serde_json::from_slice(&bytes).expect("json");
        assert_eq!(body["status"], "approved");
        assert_eq!(body["approvedBy"], "desktop_owner:local-human");

        let consumed = db
            .consume_approved_bot_approval_once(
                "bot-apr",
                &approval_id,
                &action_class,
                &payload_sha,
                policy_epoch,
                "bot-runtime",
            )
            .expect("consume approved once");
        assert_eq!(consumed["status"], "consumed");

        assert!(
            db.consume_approved_bot_approval_once(
                "bot-apr",
                &approval_id,
                &action_class,
                &payload_sha,
                policy_epoch,
                "bot-runtime",
            )
            .is_err()
        );
        let missing_root = data_dir.join("nara-missing-root");
        let ctx = Batch3Context {
            data_dir: &missing_root,
            ..ctx
        };
        let rejected = desk_storage_root(&ctx).expect_err("missing root must be rejected");
        assert_eq!(rejected.1, "desk_root_missing");
    }

    #[test]
    fn is_owner_room_message_rejects_non_string_origin_class() {
        assert!(is_owner_room_message(&json!({ "content": "hi" })));
        assert!(is_owner_room_message(
            &json!({ "originClass": null, "content": "hi" })
        ));
        assert!(is_owner_room_message(
            &json!({ "originClass": "", "content": "hi" })
        ));
        assert!(is_owner_room_message(
            &json!({ "originClass": "OWNER", "content": "hi" })
        ));
        assert!(!is_owner_room_message(
            &json!({ "originClass": "guest", "content": "hi" })
        ));
        assert!(!is_owner_room_message(
            &json!({ "originClass": 123, "content": "hi" })
        ));
        assert!(!is_owner_room_message(
            &json!({ "originClass": true, "content": "hi" })
        ));
        assert!(!is_owner_room_message(
            &json!({ "originClass": {}, "content": "hi" })
        ));
        assert!(!is_owner_room_message(
            &json!({ "originClass": [], "content": "hi" })
        ));
    }

    #[tokio::test]
    async fn room_delegate_af_rejects_non_member_paused_and_unconfirmed_tainted_rooms() {
        let db = Arc::new(DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db"));
        db.create_bot(&json!({
            "botId": "bot-del-active",
            "slug": "bot-del-active",
            "displayName": "Active Member",
            "role": "coding",
            "autonomyLevel": 3
        }))
        .expect("active bot");
        db.create_bot(&json!({
            "botId": "bot-del-paused",
            "slug": "bot-del-paused",
            "displayName": "Paused Member",
            "role": "coding",
            "autonomyLevel": 2
        }))
        .expect("paused bot");
        db.update_bot("bot-del-paused", &json!({ "state": "paused" }))
            .expect("pause member bot");
        db.create_bot(&json!({
            "botId": "bot-del-outsider",
            "slug": "bot-del-outsider",
            "displayName": "Outsider",
            "role": "coding",
            "autonomyLevel": 3
        }))
        .expect("outsider bot");
        db.create_or_upsert_p4_room(&json!({
            "roomId": "room-del-gate",
            "name": "Delegate Gate Room",
            "mode": "coordinator",
            "members": ["bot-del-active", "bot-del-paused"],
            "starterPrompt": "Clean start"
        }))
        .expect("create room");

        let model_discovery = ModelDiscoveryCache::new(None);
        let b2 = Arc::new(Batch2State::default());
        let b3 = Arc::new(Batch3State::default());
        let b4 = Arc::new(Batch4State::default());
        let host_state = HostRuntimeState::new(HostMode::Normal);
        let ingress = IngressMode::Local;
        let data_dir = std::env::temp_dir();
        let ctx = Batch3Context {
            model_discovery: &model_discovery,
            db: &db,
            b2: &b2,
            state: &b3,
            realtime: &b4,
            data_dir: &data_dir,
            host_state: &host_state,
            ingress_mode: &ingress,
            actor: "desktop_owner:local-human",
            install_token: "tok",
            version: "0.1.0",
            port: 0,
            csp_host: None,
            skip_csp: true,
            bearer_token: None,
            raw_query: None,
            body: &[],
        };

        let non_member = handle_room_delegate_af(
            "room-del-gate",
            &json!({ "botId": "bot-del-outsider", "task": "Run outsider" }),
            &ctx,
        )
        .await;
        assert_eq!(non_member.status(), StatusCode::FORBIDDEN);
        let non_member_json: Value =
            serde_json::from_slice(&non_member.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert_eq!(non_member_json["error"]["code"], "bot_not_room_member");

        let paused = handle_room_delegate_af(
            "room-del-gate",
            &json!({ "botId": "bot-del-paused", "task": "Run paused" }),
            &ctx,
        )
        .await;
        assert_eq!(paused.status(), StatusCode::CONFLICT);
        let paused_json: Value =
            serde_json::from_slice(&paused.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert_eq!(paused_json["error"]["code"], "scope_paused");

        let proj_dir =
            std::env::temp_dir().join(format!("af-proj-paused-guard-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&proj_dir).expect("mkdir proj");
        let (paused_proj, _) = db
            .create_project(&json!({
                "name": "Paused Guard Project",
                "path": proj_dir.to_string_lossy(),
                "projectMode": "coding"
            }))
            .expect("create project");
        db.set_project_kill_switch(&paused_proj.id, true)
            .expect("pause project");
        assert!(crate::policy_shadow::is_project_scope_paused(
            &db,
            &paused_proj.id
        ));
        assert!(crate::policy_shadow::is_project_scope_paused_by_id_or_path(
            &db,
            None,
            Some(&proj_dir),
        ));
        let subdir = proj_dir.join("sub/dir");
        std::fs::create_dir_all(&subdir).expect("mkdir subdir");
        assert!(crate::policy_shadow::is_project_scope_paused_by_id_or_path(
            &db,
            None,
            Some(&subdir),
        ));
        let stop_outcome = AfDelegationOutcome::FallbackPrefill {
            fallback_reason_code: "project_paused",
            reason: "paused".to_string(),
            tainted: false,
            prefill: json!({}),
        };
        assert_eq!(
            delegation_refusal_response(&stop_outcome, &ctx)
                .expect("conflict response")
                .status(),
            StatusCode::CONFLICT
        );
        for (code, expected) in [
            ("scope_paused", StatusCode::CONFLICT),
            ("estop_active", StatusCode::FORBIDDEN),
            ("host_boot_hold", StatusCode::CONFLICT),
        ] {
            let outcome = AfDelegationOutcome::FallbackPrefill {
                fallback_reason_code: code,
                reason: code.to_string(),
                tainted: false,
                prefill: json!({}),
            };
            assert_eq!(
                delegation_refusal_response(&outcome, &ctx)
                    .expect("refusal response")
                    .status(),
                expected
            );
        }
        let proj_paused_resp = handle_room_delegate_af(
            "room-del-gate",
            &json!({
                "botId": "bot-del-active",
                "projectId": paused_proj.id,
                "task": "Run on paused project"
            }),
            &ctx,
        )
        .await;
        assert_eq!(proj_paused_resp.status(), StatusCode::CONFLICT);
        let proj_paused_json: Value = serde_json::from_slice(
            &proj_paused_resp
                .into_body()
                .collect()
                .await
                .unwrap()
                .to_bytes(),
        )
        .unwrap();
        assert_eq!(proj_paused_json["error"]["code"], "project_paused");
        let direct_paused_outcome = start_af_delegation(
            &db,
            &b4,
            &data_dir,
            AfDelegationParams {
                origin: DelegationOrigin::Room {
                    room_id: "room-del-gate".to_string(),
                    card_id: None,
                    bot_id: "bot-del-active".to_string(),
                },
                project: Some(paused_proj.clone()),
                title: "Paused direct".to_string(),
                task: "Should be blocked".to_string(),
                branch_name: "feat/paused-direct".to_string(),
                provider: None,
                composition: None,
                model: None,
                effort: None,
                managed: false,
                taint: false,
                approval_binding: None,
                target_paths: None,
            },
            None,
        )
        .await;
        assert!(matches!(
            direct_paused_outcome,
            AfDelegationOutcome::FallbackPrefill {
                fallback_reason_code: "project_paused",
                ..
            }
        ));
        assert!(
            db.list_af_delegations(None, None)
                .expect("list delegations")
                .is_empty()
        );
        db.set_project_kill_switch(&paused_proj.id, false)
            .expect("resume project");
        assert!(!crate::policy_shadow::is_project_scope_paused(
            &db,
            &paused_proj.id
        ));
        assert!(
            !crate::policy_shadow::is_project_scope_paused_by_id_or_path(
                &db,
                None,
                Some(&proj_dir),
            )
        );
        let proj_resumed_resp = handle_room_delegate_af(
            "room-del-gate",
            &json!({
                "botId": "bot-del-active",
                "projectId": paused_proj.id,
                "task": "Run on resumed project"
            }),
            &ctx,
        )
        .await;
        let proj_resumed_json: Value = serde_json::from_slice(
            &proj_resumed_resp
                .into_body()
                .collect()
                .await
                .unwrap()
                .to_bytes(),
        )
        .unwrap();
        assert_ne!(proj_resumed_json["error"]["code"], "project_paused");
        let direct_resumed_outcome = start_af_delegation(
            &db,
            &b4,
            &data_dir,
            AfDelegationParams {
                origin: DelegationOrigin::Room {
                    room_id: "room-del-gate".to_string(),
                    card_id: None,
                    bot_id: "bot-del-active".to_string(),
                },
                project: Some(paused_proj.clone()),
                title: "Resumed direct".to_string(),
                task: "Should pass pause check".to_string(),
                branch_name: "feat/resumed-direct".to_string(),
                provider: None,
                composition: None,
                model: None,
                effort: None,
                managed: false,
                taint: false,
                approval_binding: None,
                target_paths: None,
            },
            None,
        )
        .await;
        assert!(!matches!(
            direct_resumed_outcome,
            AfDelegationOutcome::FallbackPrefill {
                fallback_reason_code: "project_paused",
                ..
            }
        ));
        let broken_db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("broken db");
        broken_db
            .with_write_tx(|tx| {
                tx.execute_batch("DROP TABLE projects")?;
                Ok(())
            })
            .expect("drop projects");
        assert!(crate::policy_shadow::is_project_scope_paused(
            &broken_db,
            &paused_proj.id
        ));
        assert!(crate::policy_shadow::is_project_scope_paused_by_id_or_path(
            &broken_db,
            Some(&paused_proj.id),
            None,
        ));
        let _ = std::fs::remove_dir_all(&proj_dir);

        db.send_p4_room_message(
            "room-del-gate",
            &json!({
                "originClass": "guest",
                "authorRef": "guest-ext",
                "content": "Untrusted guest input"
            }),
        )
        .expect("guest message taints room");

        let tainted_unconfirmed = handle_room_delegate_af(
            "room-del-gate",
            &json!({ "botId": "bot-del-active", "task": "Run unconfirmed tainted" }),
            &ctx,
        )
        .await;
        assert_eq!(tainted_unconfirmed.status(), StatusCode::CONFLICT);
        let tainted_json: Value = serde_json::from_slice(
            &tainted_unconfirmed
                .into_body()
                .collect()
                .await
                .unwrap()
                .to_bytes(),
        )
        .unwrap();
        assert_eq!(
            tainted_json["error"]["code"],
            "tainted_room_confirmation_required"
        );
        assert_eq!(tainted_json["taint"], 1);
        assert_eq!(tainted_json["tainted"], true);
        assert_eq!(tainted_json["requiresOwnerConfirmation"], true);
        assert_eq!(tainted_json["policyDecision"]["effect"], "ask");
        assert_eq!(
            tainted_json["policyDecision"]["effectiveClass"],
            "af_delegate"
        );
        assert!(
            db.list_af_delegations(None, None)
                .expect("list delegations")
                .is_empty()
        );

        let non_owner_ctx = Batch3Context {
            model_discovery: &model_discovery,
            db: &db,
            b2: &b2,
            state: &b3,
            realtime: &b4,
            data_dir: &data_dir,
            host_state: &host_state,
            ingress_mode: &ingress,
            actor: "mobile:readonly",
            install_token: "tok",
            version: "0.1.0",
            port: 0,
            csp_host: None,
            skip_csp: true,
            bearer_token: None,
            raw_query: None,
            body: &[],
        };
        let non_owner_confirm = handle_room_delegate_af(
            "room-del-gate",
            &json!({
                "botId": "bot-del-active",
                "task": "Attempt non-owner confirm",
                "ownerConfirmed": true
            }),
            &non_owner_ctx,
        )
        .await;
        assert_eq!(non_owner_confirm.status(), StatusCode::FORBIDDEN);
        let non_owner_json: Value = serde_json::from_slice(
            &non_owner_confirm
                .into_body()
                .collect()
                .await
                .unwrap()
                .to_bytes(),
        )
        .unwrap();
        assert_eq!(
            non_owner_json["error"]["code"],
            "owner_confirmation_forbidden"
        );

        let confirmed_without_approval = handle_room_delegate_af(
            "room-del-gate",
            &json!({
                "botId": "bot-del-active",
                "task": "Run confirmed tainted",
                "ownerConfirmed": true
            }),
            &ctx,
        )
        .await;
        assert_eq!(confirmed_without_approval.status(), StatusCode::CONFLICT);
        let approval_required_json: Value = serde_json::from_slice(
            &confirmed_without_approval
                .into_body()
                .collect()
                .await
                .unwrap()
                .to_bytes(),
        )
        .unwrap();
        assert_eq!(approval_required_json["error"]["code"], "approval_required");

        let approval = db
            .create_bot_approval_bound(af_desk_db::write_bots::CreateBotApprovalBoundInput {
                bot_id: "bot-del-active",
                run_id: "run-del-gate",
                action_id: "step-del-gate",
                action_class: "af_delegate",
                reversible: false,
                tainted: true,
                payload_sha256: &af_desk_db::af_delegate_payload_sha256(
                    "",
                    "Run confirmed tainted",
                ),
                ttl_sec: 600,
                channel: None,
            })
            .expect("create approval");
        let approval_id = approval["approvalId"].as_str().expect("approval id");
        db.approve_bot_approval_only("bot-del-active", approval_id, "local-human")
            .expect("approve");
        let tainted_confirmed = handle_room_delegate_af(
            "room-del-gate",
            &json!({
                "botId": "bot-del-active",
                "task": "Run confirmed tainted",
                "ownerConfirmed": true,
                "approvalId": approval_id,
                "runId": "run-del-gate",
                "stepId": "step-del-gate",
                "policyEpoch": approval["policyEpoch"]
            }),
            &ctx,
        )
        .await;
        assert_eq!(tainted_confirmed.status(), StatusCode::OK);
        let confirmed_json: Value = serde_json::from_slice(
            &tainted_confirmed
                .into_body()
                .collect()
                .await
                .unwrap()
                .to_bytes(),
        )
        .unwrap();
        assert_eq!(confirmed_json["delegated"], false);
        assert_eq!(
            confirmed_json["fallbackReasonCode"],
            "project_not_specified"
        );
        assert_eq!(confirmed_json["taint"], 1);
        assert_eq!(confirmed_json["tainted"], true);

        let empty_bot_id = handle_room_delegate_af(
            "room-del-gate",
            &json!({ "botId": "   ", "task": "Empty botId" }),
            &ctx,
        )
        .await;
        assert_eq!(empty_bot_id.status(), StatusCode::BAD_REQUEST);
        let empty_bot_id_json: Value =
            serde_json::from_slice(&empty_bot_id.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert_eq!(empty_bot_id_json["error"]["code"], "invalid_bot_id");

        let non_str_bot_id = handle_room_delegate_af(
            "room-del-gate",
            &json!({ "botId": 42, "task": "Non-string botId" }),
            &ctx,
        )
        .await;
        assert_eq!(non_str_bot_id.status(), StatusCode::BAD_REQUEST);
        let non_str_json: Value = serde_json::from_slice(
            &non_str_bot_id
                .into_body()
                .collect()
                .await
                .unwrap()
                .to_bytes(),
        )
        .unwrap();
        assert_eq!(non_str_json["error"]["code"], "invalid_bot_id");

        db.create_or_upsert_p4_room(&json!({
            "roomId": "room-del-empty",
            "name": "Empty Room",
            "mode": "coordinator",
            "members": []
        }))
        .expect("empty room");
        let no_member_room =
            handle_room_delegate_af("room-del-empty", &json!({ "task": "No members" }), &ctx).await;
        assert_eq!(no_member_room.status(), StatusCode::BAD_REQUEST);
        let no_member_json: Value = serde_json::from_slice(
            &no_member_room
                .into_body()
                .collect()
                .await
                .unwrap()
                .to_bytes(),
        )
        .unwrap();
        assert_eq!(no_member_json["error"]["code"], "bot_id_required");

        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO bot_guards (bot_id, guard, mode, daily_cap, per_action_cap_minor, tz)
                 VALUES ('bot-del-active', 'af_delegate', 'deny', NULL, NULL, 'UTC')",
                [],
            )
            .map_err(af_desk_db::DbError::from)
        })
        .expect("insert deny guard");
        let guard_denied = handle_room_delegate_af(
            "room-del-gate",
            &json!({
                "botId": "bot-del-active",
                "task": "Denied by guard",
                "ownerConfirmed": true
            }),
            &ctx,
        )
        .await;
        assert_eq!(guard_denied.status(), StatusCode::FORBIDDEN);
        let guard_denied_json: Value =
            serde_json::from_slice(&guard_denied.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert_eq!(guard_denied_json["error"]["code"], "af_delegate_denied");

        db.set_estop(true).expect("enable estop");
        let estop_denied = handle_room_delegate_af(
            "room-del-gate",
            &json!({
                "botId": "bot-del-active",
                "task": "Blocked by global estop",
                "ownerConfirmed": true
            }),
            &ctx,
        )
        .await;
        assert_eq!(estop_denied.status(), StatusCode::FORBIDDEN);
        let estop_denied_json: Value =
            serde_json::from_slice(&estop_denied.into_body().collect().await.unwrap().to_bytes())
                .unwrap();
        assert_eq!(estop_denied_json["error"]["code"], "estop_active");
    }

    #[test]
    fn materialize_bundled_skill_files_validates_paths_and_creates_nested_files() {
        let tmp_base =
            std::env::temp_dir().join(format!("af-materialize-skill-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp_base);
        fs::create_dir_all(&tmp_base).expect("mkdir tmp_base");

        let eval_dir = tmp_base.join("skill-eval-loop");
        fs::create_dir_all(&eval_dir).expect("mkdir eval_dir");
        let ok_dir = prepare_bundled_skill_tmp_dir(&eval_dir).expect("prepare ok_dir");
        let skill_md = materialize_bundled_skill_files(
            &eval_dir,
            &ok_dir,
            &[
                ("SKILL.md", b"# Skill"),
                ("references/desk-feature-map.md", b"# Ref"),
            ],
        )
        .expect("valid bundled skill files");
        assert!(skill_md.ends_with("SKILL.md"));
        assert_eq!(
            fs::read(ok_dir.join("references/desk-feature-map.md")).expect("read ref"),
            b"# Ref"
        );

        let err_parent =
            materialize_bundled_skill_files(&eval_dir, &ok_dir, &[("../evil.md", b"x")])
                .expect_err(".. traversal must fail");
        assert_eq!(err_parent.0, StatusCode::FORBIDDEN);
        assert_eq!(err_parent.1, "path_escape");

        let err_abs =
            materialize_bundled_skill_files(&eval_dir, &ok_dir, &[("/tmp/evil.md", b"x")])
                .expect_err("absolute path must fail");
        assert_eq!(err_abs.0, StatusCode::FORBIDDEN);
        assert_eq!(err_abs.1, "path_escape");

        let err_nul = materialize_bundled_skill_files(&eval_dir, &ok_dir, &[("a\0b.md", b"x")])
            .expect_err("NUL path must fail");
        assert_eq!(err_nul.0, StatusCode::BAD_REQUEST);
        assert_eq!(err_nul.1, "invalid_skill_path");

        let outside_dir = tmp_base.join("outside-direct");
        fs::create_dir_all(&outside_dir).expect("mkdir outside_dir");
        let err_escape_tmp =
            materialize_bundled_skill_files(&eval_dir, &outside_dir, &[("SKILL.md", b"x")])
                .expect_err("tmp_dir outside eval_root must fail");
        assert_eq!(err_escape_tmp.0, StatusCode::FORBIDDEN);
        assert_eq!(err_escape_tmp.1, "path_escape");

        #[cfg(unix)]
        {
            let sym_parent = ok_dir.join("symdir");
            std::os::unix::fs::symlink(&tmp_base, &sym_parent).expect("symlink dir");
            let err_sym =
                materialize_bundled_skill_files(&eval_dir, &ok_dir, &[("symdir/escape.md", b"x")])
                    .expect_err("symlink directory must fail");
            assert_eq!(err_sym.0, StatusCode::FORBIDDEN);
            assert_eq!(err_sym.1, "symlink_rejected");

            let sym_eval = tmp_base.join("eval-with-sym-tmp");
            let sym_outside = tmp_base.join("sym-outside");
            fs::create_dir_all(&sym_eval).expect("mkdir sym_eval");
            fs::create_dir_all(&sym_outside).expect("mkdir sym_outside");
            std::os::unix::fs::symlink(&sym_outside, sym_eval.join("tmp"))
                .expect("symlink tmp parent");
            let err_tmp_parent = prepare_bundled_skill_tmp_dir(&sym_eval)
                .expect_err("symlinked eval_canon/tmp parent must fail");
            assert_eq!(err_tmp_parent.0, StatusCode::FORBIDDEN);
            assert_eq!(err_tmp_parent.1, "symlink_rejected");
        }

        let _ = fs::remove_dir_all(&tmp_base);
    }

    #[test]
    fn merge_legacy_board_snapshot_preserves_estop_fallback_when_summary_missing() {
        let snapshot = json!({
            "kind": "snapshot",
            "bots": [{
                "botId": "existing",
                "displayName": "Existing",
                "workingCount": 1,
                "needsYouCount": 0,
                "activeRing": true,
                "estopped": true
            }]
        });
        let bots = vec![
            json!({ "botId": "existing", "displayName": "Existing", "state": "active" }),
            json!({ "botId": "new-active", "displayName": "New Active", "state": "active" }),
            json!({ "botId": "new-estopped", "displayName": "New Estopped", "state": "estopped" }),
        ];

        let global_on = merge_legacy_board_snapshot(snapshot.clone(), bots.clone(), vec![], true);
        let on_bots = global_on["bots"].as_array().expect("bots");
        assert_eq!(on_bots[0]["estopped"], true);
        assert_eq!(on_bots[1]["estopped"], true);
        assert_eq!(on_bots[2]["estopped"], true);

        let global_off = merge_legacy_board_snapshot(snapshot, bots, vec![], false);
        let off_bots = global_off["bots"].as_array().expect("bots");
        assert_eq!(off_bots[0]["estopped"], true);
        assert_eq!(off_bots[1]["estopped"], false);
        assert_eq!(off_bots[2]["estopped"], true);
    }
}
