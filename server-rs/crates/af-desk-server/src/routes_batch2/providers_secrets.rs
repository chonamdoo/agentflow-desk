use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use af_desk_db::write::{new_uuid, write_json_atomic};
use af_desk_db::{
    KNOWN_PROVIDER_IDS, is_known_provider_id, is_provider_disabled, read_disabled_providers,
    read_settings_json,
};
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};

use crate::routes_batch1::{db_error_response, run_db};
use crate::routes_batch2::{Batch2Context, parse_json_body, parse_json_body_or_empty_obj};
use crate::routes_wave0::{json_error_opts, json_response_opts};

pub async fn handle(
    method: &Method,
    path: &str,
    ctx: &Batch2Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let b1 = ctx.as_batch1();

    if path == "/provider-accounts" {
        return match *method {
            Method::GET => {
                let res = run_db(ctx.db, |db| db.list_provider_accounts()).await;
                Some(match res {
                    Ok(list) => json_response_opts(
                        StatusCode::OK,
                        &json!({ "accounts": list }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    ),
                    Err(err) => db_error_response(err, &b1),
                })
            }
            Method::POST => {
                let body = match parse_json_body(ctx.body, ctx) {
                    Ok(v) => v,
                    Err(r) => return Some(*r),
                };
                let res = run_db(ctx.db, move |db| db.create_provider_account(&body)).await;
                Some(match res {
                    Ok(acc) => {
                        json_response_opts(StatusCode::CREATED, &acc, ctx.csp_host, ctx.skip_csp)
                    }
                    Err(err) => db_error_response(err, &b1),
                })
            }
            _ => None,
        };
    }

    if path == "/provider-accounts/reorder" && *method == Method::POST {
        let body = match parse_json_body(ctx.body, ctx) {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let ids: Vec<String> = body
            .get("accountIds")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(ToString::to_string)
                    .collect()
            })
            .unwrap_or_default();
        let res = run_db(ctx.db, move |db| db.reorder_provider_accounts(&ids)).await;
        return Some(match res {
            Ok(list) => json_response_opts(
                StatusCode::OK,
                &json!({ "accounts": list }),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if path == "/provider-accounts/probe-all" && *method == Method::POST {
        let res = run_db(ctx.db, |db| db.list_provider_accounts()).await;
        return Some(match res {
            Ok(list) => {
                let results: Vec<Value> = list
                    .into_iter()
                    .map(|acc| json!({ "id": acc["id"], "ok": true }))
                    .collect();
                json_response_opts(
                    StatusCode::OK,
                    &json!({ "results": results }),
                    ctx.csp_host,
                    ctx.skip_csp,
                )
            }
            Err(err) => db_error_response(err, &b1),
        });
    }

    if let Some(rest) = path.strip_prefix("/provider-accounts/") {
        let mut parts = rest.splitn(2, '/');
        let id = parts.next().unwrap_or_default().to_string();
        if !id.is_empty() {
            match (method, parts.next()) {
                (&Method::PATCH, None) => {
                    let body = match parse_json_body(ctx.body, ctx) {
                        Ok(v) => v,
                        Err(r) => return Some(*r),
                    };
                    let res =
                        run_db(ctx.db, move |db| db.update_provider_account(&id, &body)).await;
                    return Some(match res {
                        Ok(acc) => {
                            json_response_opts(StatusCode::OK, &acc, ctx.csp_host, ctx.skip_csp)
                        }
                        Err(err) => db_error_response(err, &b1),
                    });
                }
                (&Method::DELETE, None) => {
                    let res = run_db(ctx.db, move |db| db.delete_provider_account(&id)).await;
                    return Some(match res {
                        Ok(()) => json_response_opts(
                            StatusCode::OK,
                            &json!({ "ok": true }),
                            ctx.csp_host,
                            ctx.skip_csp,
                        ),
                        Err(err) => db_error_response(err, &b1),
                    });
                }
                (&Method::POST, Some("probe")) => {
                    let res = run_db(ctx.db, move |db| db.get_provider_account(&id)).await;
                    return Some(match res {
                        Ok(acc) => json_response_opts(
                            StatusCode::OK,
                            &json!({ "id": acc["id"], "ok": true }),
                            ctx.csp_host,
                            ctx.skip_csp,
                        ),
                        Err(err) => db_error_response(err, &b1),
                    });
                }
                (&Method::POST, Some("login-command")) => {
                    let res = run_db(ctx.db, move |db| db.get_provider_account(&id)).await;
                    return Some(match res {
                        Ok(acc) => {
                            let kind = acc["providerKind"].as_str().unwrap_or("claude");
                            let cmd = if kind == "codex" {
                                "codex login"
                            } else {
                                "claude login"
                            };
                            json_response_opts(
                                StatusCode::OK,
                                &json!({ "command": cmd }),
                                ctx.csp_host,
                                ctx.skip_csp,
                            )
                        }
                        Err(err) => db_error_response(err, &b1),
                    });
                }
                _ => {}
            }
        }
    }

    if path == "/providers" && *method == Method::GET {
        let disabled_list = read_disabled_providers(ctx.data_dir);
        let providers: Vec<Value> = KNOWN_PROVIDER_IDS
            .iter()
            .map(|id| {
                let is_disabled = is_provider_disabled(id, &disabled_list);
                json!({
                    "id": id,
                    "enabled": !is_disabled,
                    "disabled": is_disabled,
                })
            })
            .collect();
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "providers": providers, "disabled": disabled_list }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if let Some(rest) = path.strip_prefix("/providers/") {
        let mut parts = rest.splitn(2, '/');
        let id = parts.next().unwrap_or_default().to_string();
        if !is_known_provider_id(&id) {
            return Some(json_error_opts(
                StatusCode::BAD_REQUEST,
                "unknown_provider",
                "Unknown provider",
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        match (method, parts.next()) {
            (&Method::GET, None) => {
                let disabled_list = read_disabled_providers(ctx.data_dir);
                let is_disabled = is_provider_disabled(&id, &disabled_list);
                return Some(json_response_opts(
                    StatusCode::OK,
                    &json!({
                        "id": id,
                        "enabled": !is_disabled,
                        "disabled": is_disabled,
                    }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
            (&Method::PATCH, None) => {
                let body = match parse_json_body(ctx.body, ctx) {
                    Ok(v) => v,
                    Err(r) => return Some(*r),
                };
                let Some(enabled) = body.get("enabled").and_then(Value::as_bool) else {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "invalid_request",
                        "Boolean field 'enabled' is required",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                };
                let data_dir = ctx.data_dir.to_path_buf();
                let pid = id.clone();
                let res = run_db(ctx.db, move |db| {
                    let mut disabled = read_disabled_providers(&data_dir);
                    if enabled {
                        disabled.retain(|x| x != &pid);
                    } else if !disabled.contains(&pid) {
                        disabled.push(pid.clone());
                    }
                    let updated = db.patch_settings_json(
                        &data_dir,
                        &json!({ "providers": { "disabled": disabled } }),
                    )?;
                    Ok((pid, enabled, updated["providers"]["disabled"].clone()))
                })
                .await;
                return Some(match res {
                    Ok((pid, en, dis)) => json_response_opts(
                        StatusCode::OK,
                        &json!({ "id": pid, "enabled": en, "disabled": dis }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    ),
                    Err(err) => db_error_response(err, &b1),
                });
            }
            (&Method::POST, Some("refresh-models")) => {
                return Some(json_response_opts(
                    StatusCode::OK,
                    &json!({ "id": id, "models": [] }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
            (&Method::GET, Some("history")) => {
                return Some(json_response_opts(
                    StatusCode::OK,
                    &json!({ "provider": id, "entries": [] }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
            (&Method::POST, Some("history/hide")) => {
                let _ = parse_json_body_or_empty_obj(ctx.body, ctx);
                return Some(json_response_opts(
                    StatusCode::OK,
                    &json!({ "ok": true, "hidden": 0 }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
            _ => {}
        }
    }

    if path == "/setup/status" && *method == Method::GET {
        let settings = read_settings_json(ctx.data_dir);
        let setup_completed = settings["setupCompleted"].as_bool().unwrap_or(false);
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "setupCompleted": setup_completed, "tools": [] }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if let Some(tool) = path.strip_prefix("/setup/login/")
        && *method == Method::POST
    {
        if !matches!(tool, "claude" | "codex" | "gh") {
            return Some(json_error_opts(
                StatusCode::BAD_REQUEST,
                "unknown_tool",
                "Unknown tool",
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        let command = match tool {
            "claude" => "claude login",
            "codex" => "codex login",
            _ => "gh auth login",
        };
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "tool": tool, "command": command }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path == "/setup/claude-sdk" && *method == Method::GET {
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "installed": true }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path == "/setup/claude-sdk/install" && *method == Method::POST {
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "ok": true, "installed": true }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path == "/setup/complete" && *method == Method::POST {
        let data_dir = ctx.data_dir.to_path_buf();
        let res = run_db(ctx.db, move |db| {
            let _ = db.patch_settings_json(&data_dir, &json!({ "setupCompleted": true }))?;
            Ok(())
        })
        .await;
        return Some(match res {
            Ok(()) => json_response_opts(
                StatusCode::OK,
                &json!({ "setupCompleted": true }),
                ctx.csp_host,
                ctx.skip_csp,
            ),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if path == "/secrets" && *method == Method::GET {
        let map = read_secrets_map(ctx.data_dir);
        let keys: Vec<Value> = map
            .keys()
            .map(|k| json!({ "key": k, "configured": true }))
            .collect();
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "secrets": keys }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if let Some(key) = path.strip_prefix("/secrets/") {
        if key.is_empty()
            || key.contains('/')
            || !key
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
        {
            return Some(json_error_opts(
                StatusCode::BAD_REQUEST,
                "invalid_secret_key",
                "Invalid secret key",
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        return match *method {
            Method::PUT => {
                let body = match parse_json_body(ctx.body, ctx) {
                    Ok(v) => v,
                    Err(r) => return Some(*r),
                };
                let Some(val) = body
                    .get("value")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                else {
                    return Some(json_error_opts(
                        StatusCode::BAD_REQUEST,
                        "invalid_request",
                        "Secret value is required",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                };
                let mut map = read_secrets_map(ctx.data_dir);
                map.insert(key.to_string(), val.to_string());
                if write_secrets_map(ctx.data_dir, &map).is_err() {
                    return Some(json_error_opts(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "write_failed",
                        "Failed to store secret",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
                Some(json_response_opts(
                    StatusCode::OK,
                    &json!({ "key": key, "configured": true }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ))
            }
            Method::DELETE => {
                let mut map = read_secrets_map(ctx.data_dir);
                map.remove(key);
                let _ = write_secrets_map(ctx.data_dir, &map);
                Some(json_response_opts(
                    StatusCode::OK,
                    &json!({ "ok": true, "key": key }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ))
            }
            _ => None,
        };
    }

    if path == "/updates" && *method == Method::GET {
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "currentVersion": ctx.version, "available": false }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    if path == "/updates/notes" && *method == Method::GET {
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "notes": [] }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }
    if matches!(
        path,
        "/updates/install" | "/updates/restart" | "/updates/rollback"
    ) && *method == Method::POST
    {
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "ok": true }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    None
}

fn read_secrets_map(data_dir: &Path) -> BTreeMap<String, String> {
    let file = data_dir.join("secrets.json");
    let Ok(raw) = fs::read_to_string(file) else {
        return BTreeMap::new();
    };
    serde_json::from_str::<BTreeMap<String, String>>(&raw).unwrap_or_default()
}

fn write_secrets_map(data_dir: &Path, map: &BTreeMap<String, String>) -> Result<(), ()> {
    let file = data_dir.join("secrets.json");
    let tmp = file.with_extension(format!("{}.tmp", new_uuid()));
    let encoded = serde_json::to_vec_pretty(map).map_err(|_| ())?;
    fs::write(&tmp, encoded).map_err(|_| ())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    }
    if fs::rename(&tmp, &file).is_err() {
        let _ = fs::remove_file(&tmp);
        let val = serde_json::to_value(map).map_err(|_| ())?;
        return write_json_atomic(&file, &val).map_err(|_| ());
    }
    Ok(())
}
