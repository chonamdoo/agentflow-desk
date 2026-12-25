use af_desk_db::InboxItemRecord;
use af_desk_db::starter_issues::{
    DEFAULT_STARTER_ISSUES_LIMIT, MAX_STARTER_ISSUES_LIMIT, StarterAfFailureSignal,
};
use bytes::Bytes;
use http::header::{CACHE_CONTROL, HeaderValue};
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::Value;

use crate::routes_batch1::{db_error_response, run_db};
use crate::routes_batch2::{Batch2Context, SCOPE_MOBILE_READONLY, SCOPE_QA_NODE};
use crate::routes_wave0::{json_error_opts, json_response_opts};

enum StarterIssuesRoute {
    List { project_id: String },
    Revalidate { project_id: String, number: i64 },
}

fn bad_request(message: &str, ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    json_error_opts(
        StatusCode::BAD_REQUEST,
        "invalid_request",
        message,
        ctx.csp_host,
        ctx.skip_csp,
    )
}

fn with_no_store(mut resp: Response<Full<Bytes>>) -> Response<Full<Bytes>> {
    resp.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

fn decode_project_id(
    raw: &str,
    ctx: &Batch2Context<'_>,
) -> Result<String, Box<Response<Full<Bytes>>>> {
    let decoded = crate::auth::decode_uri_component_strict(raw.as_bytes())
        .map_err(|()| Box::new(bad_request("Invalid percent-encoding in project id", ctx)))?;
    let trimmed = decoded.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains('\0')
        || trimmed == "."
        || trimmed.contains("..")
    {
        return Err(Box::new(bad_request("Project id is invalid", ctx)));
    }
    Ok(trimmed.to_string())
}

fn parse_positive_issue_number(
    raw: &str,
    ctx: &Batch2Context<'_>,
) -> Result<i64, Box<Response<Full<Bytes>>>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Box::new(bad_request(
            "Issue number must be a positive integer",
            ctx,
        )));
    }
    trimmed
        .parse::<i64>()
        .ok()
        .filter(|&n| n > 0)
        .ok_or_else(|| Box::new(bad_request("Issue number must be a positive integer", ctx)))
}

fn match_route(
    trimmed: &str,
    ctx: &Batch2Context<'_>,
) -> Option<Result<StarterIssuesRoute, Box<Response<Full<Bytes>>>>> {
    let rest = trimmed.strip_prefix("/projects/")?;
    let (raw_pid, tail) = rest.split_once('/')?;
    if tail == "starter-issues" {
        return Some(
            decode_project_id(raw_pid, ctx)
                .map(|project_id| StarterIssuesRoute::List { project_id }),
        );
    }
    if let Some(raw_num) = tail.strip_prefix("starter-issues/")
        && !raw_num.contains('/')
    {
        return Some(decode_project_id(raw_pid, ctx).and_then(|project_id| {
            let number = parse_positive_issue_number(raw_num, ctx)?;
            Ok(StarterIssuesRoute::Revalidate { project_id, number })
        }));
    }
    None
}

fn query_param(raw_query: Option<&str>, key: &str) -> Option<String> {
    let q = raw_query?;
    url::form_urlencoded::parse(q.as_bytes())
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.into_owned())
}

fn parse_limit_param(
    raw_query: Option<&str>,
    ctx: &Batch2Context<'_>,
) -> Result<usize, Box<Response<Full<Bytes>>>> {
    let Some(raw) = query_param(raw_query, "limit") else {
        return Ok(DEFAULT_STARTER_ISSUES_LIMIT);
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Box::new(bad_request(
            "Query parameter 'limit' must be a positive integer",
            ctx,
        )));
    }
    let parsed = trimmed
        .parse::<usize>()
        .ok()
        .filter(|&n| n > 0)
        .ok_or_else(|| {
            Box::new(bad_request(
                "Query parameter 'limit' must be a positive integer",
                ctx,
            ))
        })?;
    Ok(parsed.clamp(1, MAX_STARTER_ISSUES_LIMIT))
}

fn parse_bool_param(
    raw_query: Option<&str>,
    key: &str,
    ctx: &Batch2Context<'_>,
) -> Result<bool, Box<Response<Full<Bytes>>>> {
    let Some(raw) = query_param(raw_query, key) else {
        return Ok(false);
    };
    match raw.trim().to_ascii_lowercase().as_str() {
        "1" | "true" => Ok(true),
        "0" | "false" => Ok(false),
        _ => Err(Box::new(bad_request(
            &format!("Query parameter '{key}' must be a boolean"),
            ctx,
        ))),
    }
}

fn enforce_project_read_access(
    project_id: &str,
    ctx: &Batch2Context<'_>,
) -> Result<(), Box<Response<Full<Bytes>>>> {
    if let Some(bearer) = ctx.bearer_token.filter(|tok| tok.starts_with("cds_")) {
        let Some(verified) = ctx.state.verify_cds_token(bearer) else {
            return Err(Box::new(json_error_opts(
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                "Missing or invalid token",
                ctx.csp_host,
                ctx.skip_csp,
            )));
        };
        if verified.scope == SCOPE_QA_NODE {
            return Err(Box::new(json_error_opts(
                StatusCode::FORBIDDEN,
                "forbidden",
                "This endpoint is not permitted for a qa:node session.",
                ctx.csp_host,
                ctx.skip_csp,
            )));
        }
        if !verified.allowed_project_ids.is_empty() {
            let scope = crate::approved_recall::RecallProjectScope::from_allowed(Some(
                verified.allowed_project_ids,
            ));
            let aliases =
                crate::features::read_api::registry::Registry::aliases(ctx.db).unwrap_or_default();
            if !scope.allows(Some(project_id), &aliases) {
                return Err(Box::new(json_error_opts(
                    StatusCode::FORBIDDEN,
                    "project_forbidden",
                    "This session is not permitted to access this project.",
                    ctx.csp_host,
                    ctx.skip_csp,
                )));
            }
        }
    }
    Ok(())
}

fn collect_af_failure_signals(items: Vec<InboxItemRecord>) -> Vec<StarterAfFailureSignal> {
    let mut signals = Vec::new();
    for item in items {
        if item.resolved_at.is_some() || !item.status.trim().eq_ignore_ascii_case("open") {
            continue;
        }
        let kind = item.kind.trim().to_ascii_lowercase();
        if !matches!(
            kind.as_str(),
            "attach_failed" | "attach_stalled" | "conflict"
        ) {
            continue;
        }
        let af_obj = item
            .resolution
            .as_ref()
            .and_then(|v| v.get("af"))
            .and_then(Value::as_object);
        let run = af_obj
            .and_then(|o| o.get("run"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let card_key = af_obj
            .and_then(|o| o.get("cardKey"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let request_id = item
            .request_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        if run.is_none() && card_key.is_none() && request_id.is_none() {
            continue;
        }
        signals.push(StarterAfFailureSignal {
            run,
            card_key,
            request_id,
            updated_at: item.updated_at,
        });
    }
    signals
}

fn read_af_failure_signals(
    project_id: &str,
    ctx: &Batch2Context<'_>,
) -> Vec<StarterAfFailureSignal> {
    let Some(server_state) = ctx.server_state.as_ref() else {
        return Vec::new();
    };
    let computed = server_state
        .af_attach_read_view()
        .computed_inbox(Some(project_id));
    collect_af_failure_signals(computed)
}

pub async fn handle(
    method: &Method,
    trimmed: &str,
    ctx: &Batch2Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let matched = match_route(trimmed, ctx)?;
    if !matches!(*method, Method::GET | Method::HEAD) {
        return Some(json_error_opts(
            StatusCode::METHOD_NOT_ALLOWED,
            "method_not_allowed",
            "Starter issues endpoints are read-only.",
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    let route = match matched {
        Ok(route) => route,
        Err(resp) => return Some(*resp),
    };
    let b1 = ctx.as_batch1();

    match route {
        StarterIssuesRoute::List { project_id } => {
            if let Err(resp) = enforce_project_read_access(&project_id, ctx) {
                return Some(*resp);
            }
            let limit = match parse_limit_param(ctx.raw_query, ctx) {
                Ok(v) => v,
                Err(resp) => return Some(*resp),
            };
            let af_signals = read_af_failure_signals(&project_id, ctx);
            let res = run_db(ctx.db, move |db| {
                let mut storage_id = project_id;
                crate::features::read_api::registry::Registry::aliases(db)?
                    .storage_id(&mut storage_id);
                db.list_starter_issues(&storage_id, limit, &af_signals)
            })
            .await;
            Some(match res {
                Ok(payload) => with_no_store(json_response_opts(
                    StatusCode::OK,
                    &payload,
                    ctx.csp_host,
                    ctx.skip_csp,
                )),
                Err(err) => db_error_response(err, &b1),
            })
        }
        StarterIssuesRoute::Revalidate { project_id, number } => {
            if let Err(resp) = enforce_project_read_access(&project_id, ctx) {
                return Some(*resp);
            }
            let for_send = match parse_bool_param(ctx.raw_query, "forSend", ctx) {
                Ok(v) => v,
                Err(resp) => return Some(*resp),
            };
            if for_send && ctx.actor == SCOPE_MOBILE_READONLY {
                return Some(json_error_opts(
                    StatusCode::FORBIDDEN,
                    "readonly_scope",
                    "Read-only sessions cannot start or send a new conversation.",
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
            let expected_repo = query_param(ctx.raw_query, "repo")
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            let af_signals = read_af_failure_signals(&project_id, ctx);
            let host_mode = ctx.host_state.current_mode();
            let res = run_db(ctx.db, move |db| {
                if for_send
                    && let Err(reason) =
                        crate::policy_shadow::enforce_stop_policy(db, host_mode, false, false)
                {
                    return Ok(Err(reason));
                }
                let mut storage_id = project_id;
                crate::features::read_api::registry::Registry::aliases(db)?
                    .storage_id(&mut storage_id);
                db.revalidate_starter_issue(
                    &storage_id,
                    number,
                    expected_repo.as_deref(),
                    &af_signals,
                )
                .map(Ok)
            })
            .await;
            Some(match res {
                Ok(Err(reason)) => crate::policy_shadow::stop_deny_http_response(
                    reason,
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Ok(Ok(payload)) => with_no_store(json_response_opts(
                    StatusCode::OK,
                    &payload,
                    ctx.csp_host,
                    ctx.skip_csp,
                )),
                Err(err) => db_error_response(err, &b1),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::time::{SystemTime, UNIX_EPOCH};

    use af_desk_db::DeskDb;
    use chrono::{Duration, SecondsFormat, Utc};
    use http_body_util::BodyExt;
    use serde_json::json;
    use sha2::{Digest, Sha256};

    use crate::auth::IngressMode;
    use crate::routes_batch2::Batch2State;
    use crate::routes_wave0::HostRuntimeState;

    #[tokio::test]
    async fn project_scoped_mobile_token_returns_project_forbidden_outside_allowlist() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root =
            std::env::temp_dir().join(format!("af-starter-scope-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&root).expect("temp dir");

        let token = "cds_0123456789abcdef0123456789abcdef";
        let mut hasher = Sha256::new();
        hasher.update(token.as_bytes());
        let hash_hex: String = hasher
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let expires_at =
            (Utc::now() + Duration::days(1)).to_rfc3339_opts(SecondsFormat::Millis, true);
        let remote_access = json!({
            "devices": [{
                "id": "dev-scoped-1",
                "tokenHash": hash_hex,
                "label": "Scoped Mobile",
                "scope": "mobile:standard",
                "boundHost": "127.0.0.1:4317",
                "expiresAt": expires_at,
                "projectIds": ["proj-a"]
            }]
        });
        std::fs::write(
            root.join("remote-access.json"),
            serde_json::to_vec(&remote_access).expect("serialize"),
        )
        .expect("write remote-access");

        let state = Arc::new(Batch2State::default());
        state.load_mobile_sessions(&root);

        let migrations = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../app/apps/server/drizzle");
        let db = Arc::new(DeskDb::open(&root.join("agentflow.db"), Some(&migrations)).expect("db"));
        let host_state = HostRuntimeState::new(crate::config::HostMode::Normal);
        let ingress = IngressMode::Local;
        let ctx = Batch2Context {
            db: &db,
            state: &state,
            server_state: None,
            tailscale_serve: None,
            ssh_attach: None,
            ingress_mode: &ingress,
            attach_session: None,
            actor: "mobile:standard",
            origin: None,
            peer_ip: None,
            bearer_token: Some(token),
            tailscale_ingress_host: None,
            tailscale_authenticated: false,
            data_dir: &root,
            host_state: &host_state,
            model_discovery: None,
            install_token: "install-tok",
            version: "0.0.0-test",
            port: 4317,
            csp_host: None,
            skip_csp: true,
            raw_query: None,
            content_type: None,
            body: &[],
        };

        let resp = handle(&Method::GET, "/projects/proj-b/starter-issues", &ctx)
            .await
            .expect("handled");
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);
        let raw = resp.into_body().collect().await.expect("body").to_bytes();
        let body: Value = serde_json::from_slice(&raw).expect("json");
        assert_eq!(body["error"]["code"], json!("project_forbidden"));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn collect_af_failure_signals_extracts_open_attach_and_conflict_only() {
        let mk = |id: &str, kind: &str, status: &str| InboxItemRecord {
            id: id.to_string(),
            kind: kind.to_string(),
            status: status.to_string(),
            priority: "high".to_string(),
            notify: "failure".to_string(),
            title: "t".to_string(),
            body: None,
            project_id: Some("p1".to_string()),
            session_id: None,
            thread_id: None,
            item_id: None,
            request_id: Some("req-1".to_string()),
            issue: None,
            pr: None,
            automation_run_id: None,
            attempts: 1,
            created_at: "2026-12-13T03:00:00Z".to_string(),
            updated_at: "2026-12-13T03:05:00Z".to_string(),
            resolved_at: None,
            resolution: Some(json!({ "af": { "run": "r-1", "cardKey": "issue:a/b#1" } })),
            questions: None,
        };
        let signals = collect_af_failure_signals(vec![
            mk("af:1", "attach_failed", "open"),
            mk("af:2", "attach_stalled", "open"),
            mk("af:3", "conflict", "open"),
            mk("af:4", "attach_failed", "resolved"),
            mk("af:5", "approval", "open"),
        ]);
        assert_eq!(signals.len(), 3);
        assert_eq!(signals[0].run.as_deref(), Some("r-1"));
        assert_eq!(signals[0].card_key.as_deref(), Some("issue:a/b#1"));
    }

    #[tokio::test]
    async fn for_send_blocks_quarantine_and_adopting_host_modes_while_readonly_inspect_stays_open()
    {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "af-starter-hostmode-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).expect("temp dir");

        let migrations = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../app/apps/server/drizzle");
        let db = Arc::new(DeskDb::open(&root.join("agentflow.db"), Some(&migrations)).expect("db"));
        let now = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO projects (id, kind, name, slug, path, is_git_repo, autonomy_mode, vision_path, kill_switch, pinned, sort_order, github, created_at, updated_at)
                 VALUES ('p-mode', 'github', 'p-mode', 'p-mode', '/tmp/demo', 1, 'assisted', 'VISION.md', 0, 0, 0, '{\"owner\":\"acme\",\"repo\":\"desk\"}', ?1, ?1)",
                af_desk_db::rusqlite::params![now],
            )?;
            Ok(())
        })
        .expect("seed project");

        let state = Arc::new(Batch2State::default());
        let ingress = IngressMode::Local;
        for mode in [
            crate::config::HostMode::BootHold,
            crate::config::HostMode::Quarantine,
            crate::config::HostMode::Adopting,
        ] {
            let host_state = HostRuntimeState::new(mode);
            let ctx_send = Batch2Context {
                db: &db,
                state: &state,
                server_state: None,
                tailscale_serve: None,
                ssh_attach: None,
                ingress_mode: &ingress,
                attach_session: None,
                actor: "desktop_owner:local-human",
                origin: None,
                peer_ip: None,
                bearer_token: Some("install-tok"),
                tailscale_ingress_host: None,
                tailscale_authenticated: false,
                data_dir: &root,
                host_state: &host_state,
                model_discovery: None,
                install_token: "install-tok",
                version: "0.0.0-test",
                port: 4317,
                csp_host: None,
                skip_csp: true,
                raw_query: Some("repo=acme/desk&forSend=true"),
                content_type: None,
                body: &[],
            };
            let send_resp = handle(
                &Method::GET,
                "/projects/p-mode/starter-issues/42",
                &ctx_send,
            )
            .await
            .expect("handled");
            assert_eq!(send_resp.status(), StatusCode::CONFLICT);
            let raw = send_resp
                .into_body()
                .collect()
                .await
                .expect("body")
                .to_bytes();
            let body: Value = serde_json::from_slice(&raw).expect("json");
            assert_eq!(body["error"]["code"], json!("host_boot_hold"));

            let ctx_read = Batch2Context {
                raw_query: Some("repo=acme/desk"),
                ..ctx_send
            };
            let read_resp = handle(
                &Method::GET,
                "/projects/p-mode/starter-issues/42",
                &ctx_read,
            )
            .await
            .expect("handled");
            assert_eq!(read_resp.status(), StatusCode::OK);
        }

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn alias_project_id_resolves_storage_id_for_list_and_revalidate() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root =
            std::env::temp_dir().join(format!("af-starter-alias-{}-{nanos}", std::process::id()));
        let repo_dir = root.join("demo-repo");
        std::fs::create_dir_all(&repo_dir).expect("temp dirs");

        let migrations = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../app/apps/server/drizzle");
        let db = Arc::new(DeskDb::open(&root.join("agentflow.db"), Some(&migrations)).expect("db"));
        let now = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);
        let repo_str = repo_dir.to_string_lossy().into_owned();
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO projects (id, kind, name, slug, path, is_git_repo, autonomy_mode, vision_path, kill_switch, pinned, sort_order, github, created_at, updated_at)
                 VALUES ('stored-proj-1', 'github', 'demo', 'demo', ?1, 1, 'assisted', 'VISION.md', 0, 0, 0, '{\"owner\":\"acme\",\"repo\":\"desk\"}', ?2, ?2)",
                af_desk_db::rusqlite::params![repo_str, now],
            )?;
            Ok(())
        })
        .expect("seed project");

        {
            let conn =
                af_desk_db::rusqlite::Connection::open(root.join("projection.db")).expect("proj");
            conn.execute_batch(
                "CREATE TABLE projects (id TEXT PRIMARY KEY, path TEXT, kit_json TEXT);
                 CREATE TABLE runs (project TEXT, run TEXT, origin TEXT, card_state TEXT, desired TEXT, row_json TEXT, PRIMARY KEY (project, run));
                 CREATE TABLE cards (project TEXT, key TEXT, origin TEXT, title TEXT, provider TEXT, host TEXT, request_id TEXT, run TEXT, card_state TEXT, exec_args_json TEXT, PRIMARY KEY (project, key));
                 CREATE TABLE meta (k TEXT PRIMARY KEY, v TEXT);",
            )
            .expect("schema");
            conn.execute(
                "INSERT INTO projects (id, path, kit_json) VALUES ('public-alias-1', ?1, 'null')",
                af_desk_db::rusqlite::params![repo_str],
            )
            .expect("insert alias");
            conn.execute(
                "INSERT INTO meta (k, v) VALUES ('board_schema', 'af-board/1')",
                [],
            )
            .expect("insert meta");
        }

        let state = Arc::new(Batch2State::default());
        let host_state = HostRuntimeState::new(crate::config::HostMode::Normal);
        let ingress = IngressMode::Local;
        let ctx = Batch2Context {
            db: &db,
            state: &state,
            server_state: None,
            tailscale_serve: None,
            ssh_attach: None,
            ingress_mode: &ingress,
            attach_session: None,
            actor: "desktop_owner:local-human",
            origin: None,
            peer_ip: None,
            bearer_token: Some("install-tok"),
            tailscale_ingress_host: None,
            tailscale_authenticated: false,
            data_dir: &root,
            host_state: &host_state,
            model_discovery: None,
            install_token: "install-tok",
            version: "0.0.0-test",
            port: 4317,
            csp_host: None,
            skip_csp: true,
            raw_query: None,
            content_type: None,
            body: &[],
        };

        let list_resp = handle(
            &Method::GET,
            "/projects/public-alias-1/starter-issues",
            &ctx,
        )
        .await
        .expect("list handled");
        assert_eq!(list_resp.status(), StatusCode::OK);
        let list_raw = list_resp
            .into_body()
            .collect()
            .await
            .expect("list body")
            .to_bytes();
        let list_body: Value = serde_json::from_slice(&list_raw).expect("list json");
        assert_eq!(list_body["status"], json!("never_synced"));

        let rev_ctx = Batch2Context {
            raw_query: Some("repo=acme/desk"),
            ..ctx
        };
        let rev_resp = handle(
            &Method::GET,
            "/projects/public-alias-1/starter-issues/42",
            &rev_ctx,
        )
        .await
        .expect("revalidate handled");
        assert_eq!(rev_resp.status(), StatusCode::OK);
        let rev_raw = rev_resp
            .into_body()
            .collect()
            .await
            .expect("rev body")
            .to_bytes();
        let rev_body: Value = serde_json::from_slice(&rev_raw).expect("rev json");
        assert_eq!(rev_body["status"], json!("never_synced"));

        let _ = std::fs::remove_dir_all(&root);
    }
}
