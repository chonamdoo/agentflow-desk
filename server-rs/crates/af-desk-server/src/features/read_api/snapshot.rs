use std::future::Future;
use std::path::Path;
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use af_desk_db::{
    DeskDb, ProjectionReader,
    settings::{
        disabled_providers_from_settings, read_ui_locale, try_read_settings_json_with_reply_style,
    },
};
use bytes::Bytes;
use chrono::Utc;
use http::StatusCode;
use http::header::{
    CONTENT_ENCODING, CONTENT_LANGUAGE, CONTENT_LENGTH, CONTENT_TYPE, ETAG, HeaderValue,
};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::capability::snapshot_capabilities;
use crate::event_hub::{CachedSnapshotEtag, SnapshotEtagCache};
use crate::providers::all_provider_dtos;
use crate::routes_batch1::{
    AF_INBOX_ID_PREFIX, AfAttachReadView, Batch1Context, db_error_response, run_db,
};
use crate::routes_wave0::json_response_opts;

#[derive(Clone)]
pub(crate) struct SnapshotRevalidateCtx {
    pub presented: Vec<HeaderValue>,
    pub cache: Arc<SnapshotEtagCache>,
    pub snapshot_revision: u64,
    pub allow_fast_304: bool,
    pub accept_gzip: bool,
}

tokio::task_local! {
    static SNAPSHOT_REVALIDATE_CTX: SnapshotRevalidateCtx;
}

pub(crate) async fn with_revalidate_ctx<F>(ctx: SnapshotRevalidateCtx, fut: F) -> F::Output
where
    F: Future,
{
    SNAPSHOT_REVALIDATE_CTX.scope(ctx, fut).await
}

fn current_revalidate_ctx() -> Option<SnapshotRevalidateCtx> {
    SNAPSHOT_REVALIDATE_CTX.try_with(Clone::clone).ok()
}

fn file_fingerprint(path: &Path) -> (u64, u64, u32) {
    match std::fs::metadata(path) {
        Ok(meta) => {
            let (secs, nanos) = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| (d.as_secs(), d.subsec_nanos()))
                .unwrap_or((0, 0));
            (meta.len(), secs, nanos)
        }
        Err(_) => (0, 0, 0),
    }
}

struct SnapshotRevInputs {
    db: Arc<DeskDb>,
    data_dir: std::path::PathBuf,
    scope: crate::approved_recall::RecallProjectScope,
    host_mode: af_protocol::host_mode::HostMode,
    grant: af_policy::ElevationGrant,
    version: String,
    capabilities_json: String,
    reply_style_available: bool,
    machine_state_root: Option<String>,
    snapshot_revision: u64,
    discovery_revision: u64,
    af_attach_digest: Option<String>,
}

const SNAPSHOT_ETAG_CACHE_TTL_MS: u64 = 60_000;

fn compute_snapshot_rev_key(inputs: &SnapshotRevInputs) -> Option<[u8; 32]> {
    let (total_changes, data_version) = inputs
        .db
        .with_conn(|conn| {
            let total = conn.total_changes();
            let dv: i64 = conn.pragma_query_value(None, "data_version", |row| row.get(0))?;
            Ok((total, dv))
        })
        .ok()?;
    let mut hasher = Sha256::new();
    hasher.update(total_changes.to_le_bytes());
    hasher.update(data_version.to_le_bytes());
    hasher.update(inputs.snapshot_revision.to_le_bytes());
    hasher.update(inputs.discovery_revision.to_le_bytes());
    let settings_fp = file_fingerprint(&inputs.data_dir.join("settings.json"));
    hasher.update(settings_fp.0.to_le_bytes());
    hasher.update(settings_fp.1.to_le_bytes());
    hasher.update(settings_fp.2.to_le_bytes());
    let proj_fp = file_fingerprint(&inputs.data_dir.join("projection.db"));
    hasher.update(proj_fp.0.to_le_bytes());
    hasher.update(proj_fp.1.to_le_bytes());
    hasher.update(proj_fp.2.to_le_bytes());
    let proj_wal_fp = file_fingerprint(&inputs.data_dir.join("projection.db-wal"));
    hasher.update(proj_wal_fp.0.to_le_bytes());
    hasher.update(proj_wal_fp.1.to_le_bytes());
    hasher.update(proj_wal_fp.2.to_le_bytes());
    if let Some(db_path) = inputs.db.db_path() {
        let db_fp = file_fingerprint(db_path);
        hasher.update(db_fp.0.to_le_bytes());
        hasher.update(db_fp.1.to_le_bytes());
        hasher.update(db_fp.2.to_le_bytes());
        let mut wal_os = db_path.as_os_str().to_os_string();
        wal_os.push("-wal");
        let wal_fp = file_fingerprint(Path::new(&wal_os));
        hasher.update(wal_fp.0.to_le_bytes());
        hasher.update(wal_fp.1.to_le_bytes());
        hasher.update(wal_fp.2.to_le_bytes());
    }
    hasher.update([u8::from(inputs.reply_style_available)]);
    hasher.update(inputs.host_mode.as_str().as_bytes());
    hasher.update([0]);
    let grant_dbg = format!("{:?}", inputs.grant);
    hasher.update(grant_dbg.as_bytes());
    hasher.update([0]);
    hasher.update(inputs.version.as_bytes());
    hasher.update([0]);
    hasher.update(inputs.capabilities_json.as_bytes());
    hasher.update([0]);
    if let Some(root) = inputs.machine_state_root.as_deref() {
        hasher.update([1]);
        hasher.update(root.as_bytes());
    } else {
        hasher.update([0]);
    }
    hasher.update([0]);
    let scope_dbg = format!("{:?}", inputs.scope);
    hasher.update(scope_dbg.as_bytes());
    hasher.update([0]);
    if let Some(digest) = inputs.af_attach_digest.as_deref() {
        hasher.update([1]);
        hasher.update(digest.as_bytes());
    } else {
        hasher.update([0]);
    }
    Some(hasher.finalize().into())
}

fn snapshot_volatile_parts(payload: &Value) -> Vec<String> {
    let mut volatile = Vec::new();
    if let Some(at) = payload.get("generatedAt").and_then(Value::as_str)
        && let Ok(encoded) = serde_json::to_string(at)
    {
        volatile.push(format!("\"generatedAt\":{encoded}"));
    }
    if let Some(version) = payload.get("afInboxVersion").and_then(Value::as_object)
        && let Some(rev) = version.get("revision").and_then(Value::as_u64)
    {
        let suffix = if version.len() > 1 { "," } else { "}" };
        volatile.push(format!("\"afInboxVersion\":{{\"revision\":{rev}{suffix}"));
    }
    volatile
}

fn snapshot_cache_expiry_ms(
    automations_enabled: bool,
    af_state_present: bool,
    has_af_attach: bool,
    now_ms: u64,
) -> Option<u64> {
    if automations_enabled || (af_state_present && has_af_attach) {
        None
    } else {
        Some(now_ms.saturating_add(SNAPSHOT_ETAG_CACHE_TTL_MS))
    }
}

fn now_epoch_ms() -> u64 {
    Utc::now().timestamp_millis().max(0) as u64
}

fn compress_if_beneficial(raw: &[u8]) -> Option<Bytes> {
    if raw.len() < super::http_compress::GZIP_MIN_BYTES {
        return None;
    }
    let gz = super::http_compress::gzip_compress(raw);
    (gz.len() < raw.len()).then(|| Bytes::from(gz))
}

fn finalize_snapshot_response(
    mut resp: Response<Full<Bytes>>,
    locale: &'static str,
    tag: HeaderValue,
    include_vary_accept_encoding: bool,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Response<Full<Bytes>> {
    resp.headers_mut().insert(ETAG, tag);
    resp.headers_mut()
        .insert(CONTENT_LANGUAGE, HeaderValue::from_static(locale));
    super::etag::ensure_cache_headers(resp.headers_mut());
    if include_vary_accept_encoding {
        super::http_compress::ensure_vary_accept_encoding(resp.headers_mut());
    }
    if skip_csp {
        crate::auth::enforce_cors_credentials_guard(resp)
    } else {
        crate::auth::with_csp_header(resp, csp_host)
    }
}

fn build_snapshot_304(
    locale: &'static str,
    tag: HeaderValue,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Response<Full<Bytes>> {
    let mut resp = Response::new(Full::new(Bytes::new()));
    *resp.status_mut() = StatusCode::NOT_MODIFIED;
    finalize_snapshot_response(resp, locale, tag, true, csp_host, skip_csp)
}

fn build_snapshot_200(
    raw_body: Bytes,
    gzip_body: Option<Bytes>,
    locale: &'static str,
    tag: HeaderValue,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Response<Full<Bytes>> {
    let include_vary = raw_body.len() >= super::http_compress::GZIP_MIN_BYTES;
    let resp = match gzip_body {
        Some(gz) => {
            let gz_len = gz.len();
            Response::builder()
                .status(StatusCode::OK)
                .header(CONTENT_TYPE, "application/json")
                .header(CONTENT_ENCODING, HeaderValue::from_static("gzip"))
                .header(CONTENT_LENGTH, gz_len.to_string())
                .body(Full::new(gz))
                .unwrap_or_else(|_| Response::new(Full::new(Bytes::new())))
        }
        None => {
            let raw_len = raw_body.len();
            Response::builder()
                .status(StatusCode::OK)
                .header(CONTENT_TYPE, "application/json")
                .header(CONTENT_LENGTH, raw_len.to_string())
                .body(Full::new(raw_body))
                .unwrap_or_else(|_| Response::new(Full::new(Bytes::new())))
        }
    };
    finalize_snapshot_response(resp, locale, tag, include_vary, csp_host, skip_csp)
}

enum SnapshotRevCheck {
    Miss(Option<[u8; 32]>),
    Fast304 {
        etag_opaque: String,
        locale: &'static str,
    },
    Cached200 {
        etag_opaque: String,
        locale: &'static str,
        raw_body: Bytes,
        gzip_body: Option<Bytes>,
    },
}

pub(crate) fn insert_attach_state(af: &mut Value, view: Option<&dyn AfAttachReadView>) {
    if let Some(view) = view
        && let Some(obj) = af.as_object_mut()
    {
        obj.insert("attach".to_string(), view.attach_state());
    }
}

pub async fn handle(path: &str, ctx: &Batch1Context<'_>) -> Option<Response<Full<Bytes>>> {
    match path {
        "/snapshot" => {
            let scope = crate::mobile_project_guard::read_scope(&ctx.recall_scope);
            let data_dir = ctx.data_dir.to_path_buf();
            let version = ctx.version.to_string();
            let host_mode = ctx.host_mode;
            let grant = ctx.grant;
            let discovery = ctx.model_discovery.cloned();
            let discovery_revision = discovery.as_deref().map_or(0, |cache| cache.revision());
            let capabilities = snapshot_capabilities(&ctx.capability_probe);
            let capabilities_json = serde_json::to_string(&capabilities).unwrap_or_default();
            let reply_style_available = ctx.capability_probe.personal_reply_style_state()
                == crate::capability::State::Available;
            let af_view = ctx.af_attach.clone();
            let af_attach_digest = af_view.as_deref().map(|view| view.snapshot_state_digest());
            let can_use_rev_cache = !matches!(af_attach_digest, Some(None));
            let af_attach_digest_str = af_attach_digest.flatten();
            let machine_state_root = std::env::var("AGENT_FLOW_STATE_ROOT")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            let reval_ctx = current_revalidate_ctx();
            let rev_key = if can_use_rev_cache && let Some(rc) = reval_ctx.as_ref() {
                let rev_inputs = SnapshotRevInputs {
                    db: Arc::clone(ctx.db),
                    data_dir: data_dir.clone(),
                    scope: scope.clone(),
                    host_mode,
                    grant,
                    version: version.clone(),
                    capabilities_json: capabilities_json.clone(),
                    reply_style_available,
                    machine_state_root: machine_state_root.clone(),
                    snapshot_revision: rc.snapshot_revision,
                    discovery_revision,
                    af_attach_digest: af_attach_digest_str.clone(),
                };
                let rc_bg = rc.clone();
                let data_dir_bg = data_dir.clone();
                let discovery_bg = discovery.clone();
                let outcome = tokio::task::spawn_blocking(move || {
                    let Some(key) = compute_snapshot_rev_key(&rev_inputs) else {
                        return SnapshotRevCheck::Miss(None);
                    };
                    if !rc_bg.allow_fast_304 {
                        return SnapshotRevCheck::Miss(Some(key));
                    }
                    let Some(cached) = rc_bg.cache.lookup(&key, now_epoch_ms()) else {
                        return SnapshotRevCheck::Miss(Some(key));
                    };
                    let cli_matches = match discovery_bg.as_ref() {
                        Some(cache) => {
                            let (current_fp, fp_cached) = cache.cli_fingerprint_digest_with_hit(
                                &data_dir_bg,
                                &cached.provider_accounts,
                            );
                            if current_fp == cached.cli_fp_digest {
                                if !fp_cached && !cache.is_live_discovery_disabled() {
                                    cache.trigger_background_refresh_if_needed(
                                        &data_dir_bg,
                                        &cached.provider_accounts,
                                    );
                                }
                                true
                            } else {
                                false
                            }
                        }
                        None => cached.cli_fp_digest.is_empty(),
                    };
                    if !cli_matches {
                        return SnapshotRevCheck::Miss(Some(key));
                    }
                    if !rc_bg.presented.is_empty()
                        && super::etag::if_none_match_hits(
                            &rc_bg.presented,
                            cached.etag_opaque.as_bytes(),
                        )
                    {
                        return SnapshotRevCheck::Fast304 {
                            etag_opaque: cached.etag_opaque,
                            locale: cached.locale,
                        };
                    }
                    let Some(raw_body) = cached.raw_body else {
                        return SnapshotRevCheck::Miss(Some(key));
                    };
                    let gzip_body = if rc_bg.accept_gzip {
                        if cached.gzip_attempted {
                            cached.gzip_body
                        } else if raw_body.len() >= super::http_compress::GZIP_MIN_BYTES {
                            let gz = compress_if_beneficial(&raw_body);
                            rc_bg
                                .cache
                                .set_gzip_body(&key, &cached.etag_opaque, gz.clone());
                            gz
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    SnapshotRevCheck::Cached200 {
                        etag_opaque: cached.etag_opaque,
                        locale: cached.locale,
                        raw_body,
                        gzip_body,
                    }
                })
                .await
                .unwrap_or(SnapshotRevCheck::Miss(None));
                match outcome {
                    SnapshotRevCheck::Fast304 {
                        etag_opaque,
                        locale,
                    } => {
                        if let Ok(tag) = HeaderValue::from_str(&format!("W/\"{etag_opaque}\"")) {
                            return Some(build_snapshot_304(
                                locale,
                                tag,
                                ctx.csp_host,
                                ctx.skip_csp,
                            ));
                        }
                        None
                    }
                    SnapshotRevCheck::Cached200 {
                        etag_opaque,
                        locale,
                        raw_body,
                        gzip_body,
                    } => {
                        if let Ok(tag) = HeaderValue::from_str(&format!("W/\"{etag_opaque}\"")) {
                            return Some(build_snapshot_200(
                                raw_body,
                                gzip_body,
                                locale,
                                tag,
                                ctx.csp_host,
                                ctx.skip_csp,
                            ));
                        }
                        None
                    }
                    SnapshotRevCheck::Miss(key) => key,
                }
            } else {
                None
            };
            let has_af_attach = af_view.is_some();
            let res = run_db(ctx.db, move |db| {
                let seq = db.head_seq()?;
                let mut settings =
                    try_read_settings_json_with_reply_style(&data_dir, reply_style_available)?;
                let matrix = crate::policy_api::execution_matrix(
                    db, &data_dir, &settings, host_mode, grant,
                )?;
                let allowed_ids = scope.allowed_in(db)?;
                let owned_ids = scope.owned_in(db)?;
                let mut sessions = db.snapshot_sessions_in_projects(allowed_ids.as_deref())?;
                let mut archived_counts = db.archived_session_counts()?;
                let mut inbox =
                    db.list_inbox_for_session(Some("open"), None, None, owned_ids.as_deref(), 500)?;
                let af_inbox_version = af_view.as_deref().map(|view| {
                    let (computed, version) = view.versioned_inbox();
                    inbox.extend(computed);
                    version
                });
                let accounts = db.list_provider_accounts().unwrap_or_default();
                let automations_enabled = settings
                    .get("automations")
                    .and_then(|a| a.get("enabled"))
                    .and_then(Value::as_bool)
                    .or_else(|| {
                        settings
                            .get("factory")
                            .and_then(|f| f.get("automations"))
                            .and_then(Value::as_bool)
                    })
                    .unwrap_or(false);
                let (mut automations, mut scheduled) = if automations_enabled {
                    let mut records = db.list_automations()?;
                    let aliases = scope.aliases_in(db)?;
                    crate::mobile_project_scope::retain_automations(
                        db,
                        &aliases,
                        &scope,
                        &mut records,
                    )?;
                    let scheduled = crate::automations_catalog::upcoming_for_automations(
                        db, &records, None, &aliases, &scope, 20,
                    )?;
                    let automations = records
                        .iter()
                        .map(crate::automation_engine::automation_to_contract)
                        .collect::<Vec<_>>();
                    (automations, scheduled)
                } else {
                    (Vec::new(), json!([]))
                };
                let (orchestrator, mut pms) = db.role_session_refs()?;
                let (providers, cli_fp_digest) = match discovery {
                    Some(cache) => {
                        let (fp_digest, fp_cached) =
                            cache.cli_fingerprint_digest_with_hit(&data_dir, &accounts);
                        let items = cache.snapshot_providers(&data_dir, &accounts);
                        if !fp_cached
                            && !cache.is_live_discovery_disabled()
                            && tokio::runtime::Handle::try_current().is_ok()
                        {
                            cache.trigger_background_refresh_if_needed(&data_dir, &accounts);
                        }
                        (items, fp_digest)
                    }
                    None => (Vec::new(), String::new()),
                };
                let mut runners = db.list_runners()?;
                let home_runner = runners.iter().find(|r| r.is_home);
                let runner_status = match home_runner {
                    Some(r) => json!({
                        "state": r.state,
                        "runnerId": r.runner_id,
                        "version": r.version,
                        "providers": providers,
                        "lastError": r.last_error,
                        "responsive": r.state == "connected",
                    }),
                    None => json!({
                        "state": "disconnected",
                        "runnerId": null,
                        "version": null,
                        "providers": providers,
                        "lastError": null,
                        "responsive": false,
                    }),
                };
                let projection = ProjectionReader::for_data_dir(&data_dir);
                let af_state = if projection.registered_projects()?.is_some() {
                    let mut af = projection.build_af_state_json(machine_state_root.as_deref());
                    insert_attach_state(&mut af, af_view.as_deref());
                    Some(af)
                } else {
                    None
                };

                let mut registry = super::registry::Registry::snapshot(db, af_state.as_ref())?;
                crate::policy_shadow::populate_sessions_effective_autonomy_with_settings(
                    db,
                    &settings,
                    &mut sessions,
                );
                for session in &mut sessions {
                    registry.session(session);
                }
                for item in &mut inbox {
                    if let Some(id) = &mut item.project_id {
                        registry.public_id(id);
                    }
                }
                registry.public_keys(&mut archived_counts);
                registry.public_keys(&mut pms);
                for automation in &mut automations {
                    if let Some(Value::String(id)) = automation.pointer_mut("/target/projectId") {
                        registry.public_id(id);
                    }
                }
                if let Some(rows) = scheduled.as_array_mut() {
                    registry.public_rows(rows);
                }
                let mut af_state = af_state;
                let af_state_present = af_state.is_some();
                if scope.is_restricted() {
                    let mut filtered_projects = std::mem::take(&mut registry.projects);
                    filtered_projects.retain(|project| scope.allows(Some(&project.id), &registry));
                    registry.projects = filtered_projects;
                    inbox.retain(|item| {
                        !item.id.starts_with(AF_INBOX_ID_PREFIX)
                            || scope.allows(item.project_id.as_deref(), &registry)
                    });
                    archived_counts.retain(|pid, _| scope.allows(Some(pid), &registry));
                    pms.retain(|pid, _| scope.allows(Some(pid), &registry));
                    runners = crate::mobile_project_scope::filter_runners_in_scope(
                        db, &registry, &scope, runners,
                    )?;
                    crate::mobile_project_scope::filter_settings_value(
                        &registry,
                        &scope,
                        &mut settings,
                    );
                    if let Some(af) = af_state.as_mut() {
                        crate::mobile_project_scope::filter_af_state_value(&registry, &scope, af);
                    }
                }

                let disabled = disabled_providers_from_settings(&settings);
                let provider_descriptors = all_provider_dtos(Some(&data_dir), &disabled);

                let locale = read_ui_locale(&settings);
                let mut body = json!({
                    "seq": seq,
                    "serverVersion": version,
                    "generatedAt": Utc::now().to_rfc3339(),
                    "settings": settings,
                    "projects": registry.projects,
                    "sessions": sessions,
                    "archivedSessionCounts": archived_counts,
                    "inbox": inbox,
                    "automations": automations,
                    "scheduled": scheduled,
                    "roleSessions": {
                        "orchestrator": orchestrator,
                        "pms": pms,
                    },
                    "hostMode": host_mode,
                    "features": {
                        "automations": automations_enabled,
                    },
                    "capabilities": capabilities,
                    "executionMatrix": matrix,
                    "providers": provider_descriptors,
                    "runner": runner_status,
                    "runners": runners,
                });
                if let Some(obj) = body.as_object_mut() {
                    if let Some(af) = af_state {
                        obj.insert("af".to_string(), af);
                    }
                    if let Some(version) = af_inbox_version {
                        obj.insert("afInboxVersion".to_string(), version);
                    }
                }
                Ok((
                    body,
                    locale,
                    automations_enabled,
                    af_state_present,
                    cli_fp_digest,
                    accounts,
                ))
            })
            .await;
            Some(match res {
                Ok((
                    payload,
                    locale,
                    automations_enabled,
                    af_state_present,
                    cli_fp_digest,
                    accounts,
                )) => {
                    let encoded = serde_json::to_vec(&payload).unwrap_or_else(|_| {
                        b"{\"error\":{\"code\":\"internal\",\"message\":\"Serialization error\"}}"
                            .to_vec()
                    });
                    let raw_bytes = Bytes::from(encoded);
                    let volatile = snapshot_volatile_parts(&payload);
                    let opaque = super::etag::opaque_tag(&raw_bytes, &volatile);
                    let expires_at_ms = snapshot_cache_expiry_ms(
                        automations_enabled,
                        af_state_present,
                        has_af_attach,
                        now_epoch_ms(),
                    );
                    let allow_fast_304 = reval_ctx.as_ref().is_some_and(|rc| rc.allow_fast_304);
                    if allow_fast_304 && let Some(rc) = reval_ctx.as_ref() {
                        let is_304 = !rc.presented.is_empty()
                            && super::etag::if_none_match_hits(&rc.presented, opaque.as_bytes());
                        let (gzip_body, gzip_attempted) = if !is_304
                            && rc.accept_gzip
                            && raw_bytes.len() >= super::http_compress::GZIP_MIN_BYTES
                        {
                            let gz = if raw_bytes.len() >= 64 * 1024 {
                                let raw_owned = raw_bytes.clone();
                                tokio::task::spawn_blocking(move || {
                                    compress_if_beneficial(&raw_owned)
                                })
                                .await
                                .ok()
                                .flatten()
                            } else {
                                compress_if_beneficial(&raw_bytes)
                            };
                            (gz, true)
                        } else {
                            (None, false)
                        };
                        if let (Some(key), Some(exp)) = (rev_key, expires_at_ms) {
                            rc.cache.insert(CachedSnapshotEtag {
                                rev_key: key,
                                etag_opaque: opaque.clone(),
                                locale,
                                expires_at_ms: Some(exp),
                                cli_fp_digest,
                                provider_accounts: accounts,
                                raw_body: Some(raw_bytes.clone()),
                                gzip_body: gzip_body.clone(),
                                gzip_attempted,
                            });
                        }
                        if let Ok(tag) = HeaderValue::from_str(&format!("W/\"{opaque}\"")) {
                            return Some(if is_304 {
                                build_snapshot_304(locale, tag, ctx.csp_host, ctx.skip_csp)
                            } else {
                                build_snapshot_200(
                                    raw_bytes,
                                    gzip_body,
                                    locale,
                                    tag,
                                    ctx.csp_host,
                                    ctx.skip_csp,
                                )
                            });
                        }
                    }
                    let resp = Response::builder()
                        .status(StatusCode::OK)
                        .header(CONTENT_TYPE, "application/json")
                        .header(CONTENT_LANGUAGE, HeaderValue::from_static(locale))
                        .body(Full::new(raw_bytes))
                        .unwrap_or_else(|_| Response::new(Full::new(Bytes::new())));
                    let mut resp = if ctx.skip_csp {
                        crate::auth::enforce_cors_credentials_guard(resp)
                    } else {
                        crate::auth::with_csp_header(resp, ctx.csp_host)
                    };
                    if allow_fast_304 {
                        super::etag::mark_precomputed(&mut resp, true, opaque);
                    } else {
                        super::etag::mark(&mut resp, true, volatile);
                    }
                    resp
                }
                Err(err) => db_error_response(err, ctx),
            })
        }
        "/activity" => {
            let scope = crate::mobile_project_guard::read_scope(&ctx.recall_scope);
            let res = run_db(ctx.db, move |db| {
                if scope.is_restricted() {
                    let aliases = super::registry::Registry::aliases(db)?;
                    db.activity_summary_scoped(
                        |pid| scope.allows_or_projectless(pid, &aliases),
                        |pid| scope.allows(pid, &aliases),
                    )
                } else {
                    db.activity_summary()
                }
            })
            .await;
            Some(match res {
                Ok(payload) => {
                    json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => db_error_response(err, ctx),
            })
        }
        "/af/state" => {
            let scope = crate::mobile_project_guard::read_scope(&ctx.recall_scope);
            let data_dir = ctx.data_dir.to_path_buf();
            let af_view = ctx.af_attach.clone();
            let machine_state_root = std::env::var("AGENT_FLOW_STATE_ROOT")
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            if scope.is_restricted() {
                let res = run_db(ctx.db, move |db| {
                    let projection = ProjectionReader::for_data_dir(&data_dir);
                    let mut payload = projection.build_af_state_json(machine_state_root.as_deref());
                    insert_attach_state(&mut payload, af_view.as_deref());
                    let aliases = super::registry::Registry::aliases(db)?;
                    crate::mobile_project_scope::filter_af_state_value(
                        &aliases,
                        &scope,
                        &mut payload,
                    );
                    Ok(payload)
                })
                .await;
                return Some(match res {
                    Ok(filtered) => {
                        json_response_opts(StatusCode::OK, &filtered, ctx.csp_host, ctx.skip_csp)
                    }
                    Err(err) => db_error_response(err, ctx),
                });
            }
            let payload = tokio::task::spawn_blocking(move || {
                let projection = ProjectionReader::for_data_dir(&data_dir);
                let mut payload = projection.build_af_state_json(machine_state_root.as_deref());
                insert_attach_state(&mut payload, af_view.as_deref());
                payload
            })
            .await
            .map_err(|err| af_desk_db::DbError::Io(std::io::Error::other(err.to_string())));
            Some(match payload {
                Ok(payload) => {
                    json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => db_error_response(err, ctx),
            })
        }
        "/settings" => {
            let scope = crate::mobile_project_guard::read_scope(&ctx.recall_scope);
            let reply_style_available = ctx.capability_probe.personal_reply_style_state()
                == crate::capability::State::Available;
            let mut settings =
                try_read_settings_json_with_reply_style(ctx.data_dir, reply_style_available);
            if scope.is_restricted()
                && let Ok(value) = &mut settings
            {
                let aliases = match run_db(ctx.db, super::registry::Registry::aliases).await {
                    Ok(aliases) => aliases,
                    Err(err) => return Some(db_error_response(err, ctx)),
                };
                crate::mobile_project_scope::filter_settings_value(&aliases, &scope, value);
            }
            Some(match settings {
                Ok(settings) => {
                    let locale = read_ui_locale(&settings);
                    let mut resp =
                        json_response_opts(StatusCode::OK, &settings, ctx.csp_host, ctx.skip_csp);
                    resp.headers_mut()
                        .insert(CONTENT_LANGUAGE, HeaderValue::from_static(locale));
                    super::etag::mark(&mut resp, true, Vec::new());
                    resp
                }
                Err(err) => db_error_response(err, ctx),
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use af_desk_db::InboxItemRecord;

    use super::*;

    struct FixedView;

    impl AfAttachReadView for FixedView {
        fn attach_state(&self) -> Value {
            json!({ "running": false, "reason": "not_started", "blocked": [] })
        }

        fn computed_inbox(&self, _project_id: Option<&str>) -> Vec<InboxItemRecord> {
            Vec::new()
        }

        fn versioned_inbox(&self) -> (Vec<InboxItemRecord>, Value) {
            (Vec::new(), json!({ "serverId": "s", "revision": 1 }))
        }
    }

    #[test]
    fn insert_attach_state_omits_the_key_without_a_view_and_never_writes_null() {
        let mut af = json!({ "cards": [] });
        insert_attach_state(&mut af, None);
        assert!(
            af.as_object().is_some_and(|o| !o.contains_key("attach")),
            "{af}"
        );

        insert_attach_state(&mut af, Some(&FixedView));
        assert!(af["attach"].is_object(), "{af}");
        assert_eq!(af["attach"]["reason"], "not_started");
    }

    #[test]
    fn snapshot_etag_cache_enforces_body_budget_and_lazy_gzip() {
        let cache = SnapshotEtagCache::default();
        let key_a = [1u8; 32];
        let key_b = [2u8; 32];
        let key_big = [3u8; 32];
        let raw_a = Bytes::from(vec![b'a'; 1500]);
        cache.insert(CachedSnapshotEtag {
            rev_key: key_a,
            etag_opaque: "tag-a".to_string(),
            locale: "en",
            expires_at_ms: Some(10_000),
            cli_fp_digest: "fp".to_string(),
            provider_accounts: Vec::new(),
            raw_body: Some(raw_a.clone()),
            gzip_body: None,
            gzip_attempted: false,
        });
        let gz_a = compress_if_beneficial(&raw_a).expect("gz");
        cache.set_gzip_body(&key_a, "tag-a", Some(gz_a.clone()));
        let hit_a = cache.lookup(&key_a, 100).expect("hit_a");
        assert!(hit_a.gzip_attempted);
        assert_eq!(hit_a.gzip_body.as_ref(), Some(&gz_a));
        assert_eq!(hit_a.raw_body.as_ref(), Some(&raw_a));

        let oversized = Bytes::from(vec![b'x'; 2 * 1024 * 1024 + 1]);
        cache.insert(CachedSnapshotEtag {
            rev_key: key_big,
            etag_opaque: "tag-big".to_string(),
            locale: "en",
            expires_at_ms: Some(10_000),
            cli_fp_digest: "fp".to_string(),
            provider_accounts: Vec::new(),
            raw_body: Some(oversized),
            gzip_body: None,
            gzip_attempted: false,
        });
        let hit_big = cache.lookup(&key_big, 100).expect("hit_big");
        assert!(hit_big.raw_body.is_none());
        assert_eq!(hit_big.etag_opaque, "tag-big");

        let chunk = Bytes::from(vec![b'b'; 1_800_000]);
        for i in 0u8..6 {
            let mut k = [0u8; 32];
            k[0] = 10 + i;
            cache.insert(CachedSnapshotEtag {
                rev_key: k,
                etag_opaque: format!("t-{i}"),
                locale: "en",
                expires_at_ms: Some(10_000),
                cli_fp_digest: "fp".to_string(),
                provider_accounts: Vec::new(),
                raw_body: Some(chunk.clone()),
                gzip_body: None,
                gzip_attempted: false,
            });
        }
        assert!(
            cache
                .lookup(&key_a, 100)
                .expect("meta kept")
                .raw_body
                .is_none()
        );
        cache.insert(CachedSnapshotEtag {
            rev_key: key_b,
            etag_opaque: "tag-b".to_string(),
            locale: "en",
            expires_at_ms: Some(10_000),
            cli_fp_digest: "fp".to_string(),
            provider_accounts: Vec::new(),
            raw_body: Some(Bytes::from_static(b"{}")),
            gzip_body: None,
            gzip_attempted: false,
        });
        assert!(
            cache
                .lookup(&key_b, 100)
                .expect("newest kept")
                .raw_body
                .is_some()
        );
    }
}
