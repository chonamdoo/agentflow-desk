use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use desk_protocol::{DeskClient, DeskConfig};
use gpui::{App, AppContext, Window};
use serde_json::Value;

use crate::backend::BackendController;
use crate::provider_accounts_view::ProviderAccountsViewState;
use crate::settings_pane::{SettingsPane, SettingsPaneCallbacks, SettingsTab};
use crate::ui_components::factory_stop::FactoryStopControl;
use crate::ui_components::nara::NaraDisplayLang;

use super::{
    BackendPump, TempDirGuard, measure_rendered_live_settings_pane, start_isolated_desk_server,
};

fn fetch_json_via_tcp(base_url: &str, path: &str, token: &str) -> Result<Value, String> {
    let host_port = base_url
        .strip_prefix("http://")
        .ok_or_else(|| format!("unsupported base_url: {base_url}"))?;
    let mut stream = TcpStream::connect(host_port).map_err(|e| format!("tcp connect: {e}"))?;
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .map_err(|e| format!("set_read_timeout: {e}"))?;
    let req = format!(
        "GET {path} HTTP/1.1\r\nHost: {host_port}\r\nAuthorization: Bearer {token}\r\nConnection: close\r\n\r\n"
    );
    stream
        .write_all(req.as_bytes())
        .map_err(|e| format!("tcp write: {e}"))?;
    let mut buf = Vec::new();
    stream
        .read_to_end(&mut buf)
        .map_err(|e| format!("tcp read: {e}"))?;
    let text = String::from_utf8(buf).map_err(|e| format!("utf8 response: {e}"))?;
    let (head, body) = text
        .split_once("\r\n\r\n")
        .ok_or_else(|| "missing HTTP header terminator".to_string())?;
    let status = head.lines().next().unwrap_or_default();
    if !status.contains(" 200 ") {
        return Err(format!("unexpected status '{status}': {body}"));
    }
    serde_json::from_str(body).map_err(|e| format!("json parse: {e} body={body}"))
}

#[cfg(feature = "gallery-observe")]
fn assert_toggle_button_text(
    phase: &str,
    nodes: &[gpui::observe::ObservedNode],
    button_id: &str,
    expected_text: &str,
) -> Result<(), String> {
    let button_idx = nodes
        .iter()
        .position(|node| node.id.as_deref() == Some(button_id))
        .ok_or_else(|| format!("{phase}: missing observed node with id '{button_id}'"))?;
    let mut texts = Vec::new();
    for (idx, node) in nodes.iter().enumerate() {
        let Some(obs_text) = node.text.as_ref() else {
            continue;
        };
        let mut cursor = Some(idx);
        let mut inside_button = false;
        while let Some(cur) = cursor {
            if cur == button_idx {
                inside_button = true;
                break;
            }
            cursor = nodes.get(cur).and_then(|item| item.parent);
        }
        if inside_button {
            texts.push(obs_text.text.trim().to_string());
        }
    }
    if texts != [expected_text] {
        return Err(format!(
            "{phase}: button '{button_id}' text={texts:?}, expected [{expected_text:?}]"
        ));
    }
    Ok(())
}

#[cfg(feature = "gallery-observe")]
fn observe_models_tab_en(
    pane: &gpui::Entity<SettingsPane>,
    window: &mut Window,
    cx: &mut App,
) -> Vec<gpui::observe::ObservedNode> {
    use crate::theme::{ThemeMode, ThemePalette};
    use gpui::{AvailableSpace, IntoElement, ParentElement, Styled, div, point, px, size};

    pane.update(cx, |p, cx| {
        p.preserve_display_lang(NaraDisplayLang::En);
        p.active_tab = SettingsTab::Models;
        cx.notify();
    });
    let content = pane.update(cx, |p, cx| {
        p.render_pane_content(ThemePalette::for_mode(ThemeMode::Dark), true, true, cx)
    });
    let mut en_root = div()
        .w(px(1024.0))
        .px(px(crate::theme::space::S6U))
        .py(px(crate::theme::space::S6U))
        .child(content)
        .into_any_element();
    window.observe_begin();
    en_root.prepaint_as_root(
        point(px(0.0), px(0.0)),
        size(
            AvailableSpace::Definite(px(1024.0)),
            AvailableSpace::Definite(px(800.0)),
        ),
        window,
        cx,
    );
    let nodes = window.observe_take();
    pane.update(cx, |p, cx| {
        p.preserve_display_lang(NaraDisplayLang::Ko);
        cx.notify();
    });
    nodes
}

pub(super) fn verify_mobile_allow_account_management_real_server_e2e(
    window: &mut Window,
    cx: &mut App,
) -> Result<(), String> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "af-mobile-acct-mgmt-gpui-e2e-{}-{nanos}",
        std::process::id()
    ));
    let data_dir = root.join("data");
    let fake_host_home = root.join("fake-host-home");
    std::fs::create_dir_all(&data_dir).map_err(|e| format!("mkdir data_dir: {e}"))?;
    std::fs::create_dir_all(&fake_host_home).map_err(|e| format!("mkdir fake_host_home: {e}"))?;
    let _tmp_guard = TempDirGuard(root.clone());

    let token = "mobile-acct-mgmt-gpui-e2e-synthetic-token-0123456789";
    let (base_url, mut server) =
        start_isolated_desk_server(&root, &data_dir, &fake_host_home, token);
    let runtime =
        Arc::new(tokio::runtime::Runtime::new().map_err(|e| format!("tokio runtime: {e}"))?);
    let check_client = DeskClient::new(DeskConfig::new(&base_url, token).expect("DeskConfig"))
        .expect("DeskClient");

    let (ui_tx, ui_rx) = async_channel::unbounded();
    let backend = Arc::new(BackendController::new(Arc::clone(&runtime), ui_tx));
    let client = DeskClient::new(DeskConfig::new(&base_url, token).expect("DeskConfig"))
        .expect("DeskClient");
    backend.connect_client(client);
    backend.refresh_settings_document();

    let factory_stop = cx.new(|_| FactoryStopControl::new(|_| false));
    let backend_for_pane = Arc::clone(&backend);
    let pane = cx.new(|cx| {
        let mut p = SettingsPane::new(
            cx,
            factory_stop,
            SettingsPaneCallbacks {
                on_patch_settings: Arc::new(move |patch| {
                    let conn = backend_for_pane.connection_generation();
                    backend_for_pane.patch_settings_document(conn, patch);
                    true
                }),
                ..SettingsPaneCallbacks::default()
            },
        );
        p.active_tab = SettingsTab::Models;
        p
    });
    let mut accounts_state = ProviderAccountsViewState::default();
    let mut pump = BackendPump::new(&ui_rx, &pane, &mut accounts_state);

    pane.update(cx, |p, cx| {
        if p.toggle_mobile_account_management(cx) {
            return Err("mobile-mgmt-pre-load: toggle must be blocked while loading".to_string());
        }
        if p.settings.mobile.allow_account_management {
            return Err(
                "mobile-mgmt-pre-load: value mutated while blocked during loading".to_string(),
            );
        }
        Ok(())
    })?;

    pump.wait_until(
        "mobile-mgmt-initial",
        cx,
        Duration::from_secs(10),
        |_, _, c| c.snapshots >= 1 && c.settings_loads_ok >= 1,
    )?;
    pane.read_with(cx, |p, _| {
        if p.settings.mobile.allow_account_management {
            return Err(
                "mobile-mgmt-initial: allow_account_management must default to false".to_string(),
            );
        }
        Ok(())
    })?;
    let verify_server_value = |phase: &str, expected: bool| -> Result<(), String> {
        runtime.block_on(async {
            let doc = check_client
                .get_settings_document()
                .await
                .map_err(|e| format!("{phase}: GET /api/settings failed: {e}"))?;
            if doc.mobile.allow_account_management != expected {
                return Err(format!(
                    "{phase}: GET /api/settings allow_account_management={} expected {expected}",
                    doc.mobile.allow_account_management
                ));
            }
            let snap = check_client
                .get_snapshot()
                .await
                .map_err(|e| format!("{phase}: GET /api/snapshot failed: {e}"))?;
            let snap_val = snap.settings["mobile"]["allowAccountManagement"]
                .as_bool()
                .unwrap_or(false);
            if snap_val != expected {
                return Err(format!(
                    "{phase}: GET /api/snapshot mobile.allowAccountManagement={snap_val} expected {expected}"
                ));
            }
            let acct_json = fetch_json_via_tcp(&base_url, "/api/provider-accounts", token)
                .map_err(|e| format!("{phase}: GET /api/provider-accounts failed: {e}"))?;
            if acct_json["mobileAllowAccountManagement"].as_bool() != Some(expected) {
                return Err(format!(
                    "{phase}: /api/provider-accounts mobileAllowAccountManagement={:?} expected {expected}",
                    acct_json["mobileAllowAccountManagement"]
                ));
            }
            Ok(())
        })
    };
    verify_server_value("mobile-mgmt-initial", false)?;

    pump.drain("mobile-mgmt-enable", cx)?;
    pane.update(cx, |p, cx| {
        if !p.toggle_mobile_account_management(cx) {
            return Err("mobile-mgmt-enable: first toggle rejected".to_string());
        }
        if !p.is_mobile_account_mgmt_saving() {
            return Err("mobile-mgmt-enable: expected saving flag while in flight".to_string());
        }
        if p.toggle_mobile_account_management(cx) {
            return Err("mobile-mgmt-enable: duplicate toggle was not blocked".to_string());
        }
        Ok(())
    })?;
    pump.wait_until(
        "mobile-mgmt-enable",
        cx,
        Duration::from_secs(10),
        |_, _, c| c.settings_patches_ok >= 1 || c.settings_patches_err >= 1,
    )?;
    if pump.counters.settings_patches_err != 0 || pump.counters.settings_patches_ok != 1 {
        return Err(format!(
            "mobile-mgmt-enable: unexpected patch counters ok={} err={}",
            pump.counters.settings_patches_ok, pump.counters.settings_patches_err
        ));
    }
    pane.read_with(cx, |p, _| {
        if !p.settings.mobile.allow_account_management {
            return Err("mobile-mgmt-enable: pane did not remain true".to_string());
        }
        if p.is_mobile_account_mgmt_saving() {
            return Err("mobile-mgmt-enable: saving flag stayed true after save".to_string());
        }
        Ok(())
    })?;
    verify_server_value("mobile-mgmt-enable", true)?;

    pane.update(cx, |p, cx| {
        p.preserve_display_lang(NaraDisplayLang::Ko);
        p.active_tab = SettingsTab::Models;
        cx.notify();
    });
    measure_rendered_live_settings_pane(&pump, window, cx)?;
    #[cfg(feature = "gallery-observe")]
    {
        let en_nodes = observe_models_tab_en(&pane, window, cx);
        super::assert_observed_no_failover_controls(
            "mobile-mgmt-en Models@1024",
            &en_nodes,
            &["Allow mobile account management"],
        )?;
        assert_toggle_button_text(
            "mobile-mgmt-en-on",
            &en_nodes,
            "settings-mobile-account-management",
            "On",
        )?;
    }

    pump.drain("mobile-mgmt-restore-false", cx)?;
    let ok_before_restore = pump.counters.settings_patches_ok;
    pane.update(cx, |p, cx| {
        if !p.toggle_mobile_account_management(cx) {
            return Err("mobile-mgmt-restore-false: toggle rejected".to_string());
        }
        Ok(())
    })?;
    pump.wait_until(
        "mobile-mgmt-restore-false",
        cx,
        Duration::from_secs(10),
        |_, _, c| c.settings_patches_ok > ok_before_restore || c.settings_patches_err >= 1,
    )?;
    if pump.counters.settings_patches_err != 0 {
        return Err("mobile-mgmt-restore-false: PATCH failed".to_string());
    }
    pane.read_with(cx, |p, _| {
        if p.settings.mobile.allow_account_management {
            return Err("mobile-mgmt-restore-false: pane did not restore to false".to_string());
        }
        if p.is_mobile_account_mgmt_saving() {
            return Err("mobile-mgmt-restore-false: saving flag stayed true".to_string());
        }
        Ok(())
    })?;
    verify_server_value("mobile-mgmt-restore-false", false)?;
    #[cfg(feature = "gallery-observe")]
    {
        let en_nodes = observe_models_tab_en(&pane, window, cx);
        assert_toggle_button_text(
            "mobile-mgmt-en-off",
            &en_nodes,
            "settings-mobile-account-management",
            "Off",
        )?;
    }

    server.shutdown();
    pump.drain("mobile-mgmt-offline-rollback", cx)?;
    pane.update(cx, |p, cx| {
        p.notice = None;
        if !p.toggle_mobile_account_management(cx) {
            return Err("mobile-mgmt-offline-rollback: toggle rejected".to_string());
        }
        Ok(())
    })?;
    pump.wait_until(
        "mobile-mgmt-offline-rollback",
        cx,
        Duration::from_secs(10),
        |_, _, c| c.settings_patches_err >= 1,
    )?;
    pane.read_with(cx, |p, _| {
        if p.settings.mobile.allow_account_management {
            return Err("mobile-mgmt-offline-rollback: expected rollback to false".to_string());
        }
        if p.is_mobile_account_mgmt_saving() {
            return Err("mobile-mgmt-offline-rollback: saving flag not cleared".to_string());
        }
        if !p
            .notice
            .as_ref()
            .is_some_and(|(msg, is_err)| *is_err && !msg.trim().is_empty())
        {
            return Err("mobile-mgmt-offline-rollback: expected error notice".to_string());
        }
        Ok(())
    })?;

    drop(backend);
    println!(
        "mobile_allow_account_management_real_server_e2e: PASSED default=false enable=true restore=false offline_rollback=false"
    );
    Ok(())
}
