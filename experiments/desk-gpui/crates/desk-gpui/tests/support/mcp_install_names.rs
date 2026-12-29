use super::*;

const TARGETS: [&str; 3] = ["claude", "codex", "agy"];

pub(super) async fn verify(
    cx: &mut AsyncApp,
    window: AnyWindowHandle,
    app: &Entity<DeskApp>,
    ui: &async_channel::Sender<BackendMsg>,
    base_url: &str,
) -> Result<(), String> {
    let names = server_names(base_url)?;
    let wanted = format!("네이티브 설정 파일 동기화 ({})", names.join(" / "));
    let entry = first_catalog_entry(base_url)?;
    ui.try_send(BackendMsg::OpenMcpMarketplaceInstall {
        entry: Box::new(entry),
        existing: None,
    })
    .map_err(|e| e.to_string())?;
    let mut last_state = String::new();
    wait_for(
        cx,
        "the install window is open with the server names",
        WAIT_TIMEOUT,
        |cx| {
            draw_window(window, cx)?;
            app.read_with(cx, |app, cx| {
                let modal = app.mcp_install_modal.read(cx);
                let label = modal.state.native_sync_label();
                last_state = format!(
                    "open={} has_entry={} wanted={wanted:?} actual={label:?}",
                    app.show_mcp_install_modal,
                    modal.state.entry.is_some()
                );
                app.show_mcp_install_modal && modal.state.entry.is_some() && label == wanted
            })
            .map_err(|e| e.to_string())
        },
    )
    .await
    .map_err(|err| format!("{err} ({last_state})"))?;
    ui.try_send(BackendMsg::CloseMcpMarketplaceInstall)
        .map_err(|e| e.to_string())?;
    wait_for(cx, "the install window is closed", WAIT_TIMEOUT, |cx| {
        app.read_with(cx, |app, _| !app.show_mcp_install_modal)
            .map_err(|e| e.to_string())
    })
    .await?;
    println!("mcp_install_names: PASSED {wanted}");
    Ok(())
}

fn server_names(base_url: &str) -> Result<Vec<String>, String> {
    let (status, snapshot) = http_json(base_url, "GET", "/api/snapshot", HOST_TOKEN, None);
    let providers = snapshot["providers"]
        .as_array()
        .filter(|_| status == 200)
        .ok_or_else(|| format!("GET /api/snapshot HTTP {status} has no providers"))?;
    for required in TARGETS {
        if !providers.iter().any(|provider| provider["id"] == required) {
            return Err(format!("the server did not name {required}"));
        }
    }
    let names = providers
        .iter()
        .map(|provider| {
            let id = provider["id"].as_str().unwrap_or("<missing>");
            provider["displayName"]
                .as_str()
                .filter(|name| !name.trim().is_empty())
                .map(str::to_string)
                .ok_or_else(|| format!("the server did not name {id}"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    if names.is_empty() {
        return Err("GET /api/snapshot returned empty providers".to_string());
    }
    Ok(names)
}

fn first_catalog_entry(base_url: &str) -> Result<desk_protocol::McpCatalogEntry, String> {
    let path = "/api/mcp-marketplace/catalog";
    let (status, body) = http_json(base_url, "GET", path, HOST_TOKEN, None);
    serde_json::from_value::<desk_protocol::McpMarketplaceCatalogResponse>(body)
        .map_err(|e| format!("GET {path} HTTP {status}: {e}"))?
        .entries
        .into_iter()
        .next()
        .ok_or_else(|| "the catalog is empty".to_string())
}
