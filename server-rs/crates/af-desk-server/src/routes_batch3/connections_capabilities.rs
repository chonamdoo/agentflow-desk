use af_desk_db::personal_connections::actions::PersonalActionKind;
use af_desk_db::telegram_receive::connector_supports_auto_receive;
use bytes::Bytes;
use http::header::{ALLOW, HeaderValue};
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde::Serialize;
use serde_json::Value;

use crate::http_primitives::with_no_store;
use crate::personal_connections::imap;
use crate::routes_batch3::Batch3Context;
use crate::routes_batch3::connectors_runtime::{supports_outbound_send, supports_receive};
use crate::routes_wave0::json_response_opts;

const CHANNEL_IDS: [&str; 12] = [
    "gmail",
    "imap",
    "telegram",
    "slack",
    "discord",
    "whatsapp",
    "x",
    "linkedin",
    "threads",
    "webhook",
    "personal_mail",
    "personal_calendar",
];

const MCP_SCOPE_MODES: [&str; 2] = ["all_allowed_bots", "selected_bots_only"];
const EXTERNAL_BOT_FIXED_LOCKS: [&str; 3] = ["read_only", "no_tools", "no_host_access"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelCapabilities {
    pub id: &'static str,
    pub can_receive: bool,
    pub can_draft: bool,
    pub can_send_after_approval: bool,
    pub supports_smtp: bool,
    pub read_only_mode: bool,
    pub requires_desktop_setup: bool,
    pub supports_auto_ingest: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpConnectionsCapabilities {
    pub scope_modes: &'static [&'static str],
    pub desktop_only_install: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalBotCatalogEntry {
    pub id: &'static str,
    pub status: &'static str,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalBotsCapabilities {
    pub pairing_supported: bool,
    pub opt_in_default_off: bool,
    pub fixed_security_locks: &'static [&'static str],
    pub one_click_revoke: bool,
    pub catalog: Vec<ExternalBotCatalogEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteRelayCapabilities {
    pub enabled: bool,
    pub connected: bool,
    pub state: &'static str,
    pub default_scope: &'static str,
    pub read_only_default: bool,
    pub opt_in_default_off: bool,
    pub requires_verified_session: bool,
    pub active_sessions: usize,
    pub supports_host_mode: bool,
    pub kr_only: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error_code: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionsCapabilitiesResponse {
    pub channels: Vec<ChannelCapabilities>,
    pub mcp: McpConnectionsCapabilities,
    pub external_bots: ExternalBotsCapabilities,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote_relay: Option<RemoteRelayCapabilities>,
}

fn imap_presets_support_smtp() -> bool {
    imap::verified_provider_presets()
        .as_array()
        .is_some_and(|presets| {
            presets
                .iter()
                .any(|preset| preset.get("smtpSupported") == Some(&Value::Bool(true)))
        })
}

fn supports_reply_draft(service_kind: &str) -> bool {
    [
        PersonalActionKind::MailSend,
        PersonalActionKind::ChannelSend,
    ]
    .iter()
    .any(|action| action.service_kind() == service_kind)
}

fn supports_personal_action(service_kind: &str) -> bool {
    [
        PersonalActionKind::MailSend,
        PersonalActionKind::ChannelSend,
        PersonalActionKind::CalendarCreate,
    ]
    .iter()
    .any(|action| action.service_kind() == service_kind)
}

fn build_channel_capability(id: &'static str, imap_smtp_supported: bool) -> ChannelCapabilities {
    let (
        can_receive,
        can_draft,
        can_send_after_approval,
        supports_smtp,
        requires_desktop_setup,
        supports_auto_ingest,
    ) = match id {
        "webhook" => (true, false, false, false, true, false),
        "personal_mail" => (
            true,
            supports_reply_draft("gmail"),
            supports_personal_action("gmail"),
            false,
            true,
            false,
        ),
        "personal_calendar" => (
            true,
            supports_reply_draft("google_calendar"),
            supports_personal_action("google_calendar"),
            false,
            true,
            false,
        ),
        _ => {
            let db_kind = if id == "imap" { "imap_smtp" } else { id };
            let can_receive = supports_receive(db_kind);
            let can_draft = supports_reply_draft(db_kind);
            let can_send_after_approval = supports_outbound_send(db_kind);
            let supports_smtp = id == "imap" && imap_smtp_supported;
            let supports_auto_ingest = connector_supports_auto_receive(db_kind);
            (
                can_receive,
                can_draft,
                can_send_after_approval,
                supports_smtp,
                true,
                supports_auto_ingest,
            )
        }
    };
    let read_only_mode = can_receive && !can_draft && !can_send_after_approval;
    ChannelCapabilities {
        id,
        can_receive,
        can_draft,
        can_send_after_approval,
        supports_smtp,
        read_only_mode,
        requires_desktop_setup,
        supports_auto_ingest,
    }
}

pub fn build_connections_capabilities(
    external_pairing_supported: bool,
) -> ConnectionsCapabilitiesResponse {
    build_connections_capabilities_with_relay(external_pairing_supported, None)
}

pub fn build_connections_capabilities_with_relay(
    external_pairing_supported: bool,
    remote_relay_status: Option<&crate::encrypted_remote_ingress::RemoteRelayStatusSnapshot>,
) -> ConnectionsCapabilitiesResponse {
    let imap_smtp_supported = imap_presets_support_smtp();
    let channels = CHANNEL_IDS
        .iter()
        .copied()
        .map(|id| build_channel_capability(id, imap_smtp_supported))
        .collect();
    let remote_relay = remote_relay_status.and_then(|snap| {
        if !snap.enabled {
            return None;
        }
        Some(RemoteRelayCapabilities {
            enabled: snap.enabled,
            connected: snap.connected,
            state: snap.state.as_str(),
            default_scope: crate::encrypted_remote_ingress::REMOTE_SCOPE_MOBILE_READONLY,
            read_only_default: true,
            opt_in_default_off: true,
            requires_verified_session: true,
            active_sessions: snap.active_sessions,
            supports_host_mode: snap.supports_host_mode,
            kr_only: snap.kr_only,
            last_error_code: snap.last_error_code.clone(),
        })
    });
    ConnectionsCapabilitiesResponse {
        channels,
        mcp: McpConnectionsCapabilities {
            scope_modes: &MCP_SCOPE_MODES,
            desktop_only_install: true,
        },
        external_bots: ExternalBotsCapabilities {
            pairing_supported: external_pairing_supported,
            opt_in_default_off: true,
            fixed_security_locks: &EXTERNAL_BOT_FIXED_LOCKS,
            one_click_revoke: true,
            catalog: vec![
                ExternalBotCatalogEntry {
                    id: "muse_ai",
                    status: "planned",
                },
                ExternalBotCatalogEntry {
                    id: "pickle",
                    status: "planned",
                },
            ],
        },
        remote_relay,
    }
}

pub async fn handle(method: &Method, ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    if *method != Method::GET {
        let mut resp = with_no_store(ctx.err(
            StatusCode::METHOD_NOT_ALLOWED,
            "method_not_allowed",
            "Only GET is allowed on /api/connections/capabilities",
        ));
        resp.headers_mut()
            .insert(ALLOW, HeaderValue::from_static("GET"));
        return resp;
    }
    let relay_snapshot = ctx.state.remote_relay_status.snapshot();
    let payload = build_connections_capabilities_with_relay(
        ctx.state.external_paired_bots().is_enabled(),
        Some(&relay_snapshot),
    );
    with_no_store(json_response_opts(
        StatusCode::OK,
        &payload,
        ctx.csp_host,
        ctx.skip_csp,
    ))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use af_desk_db::{ConnectorRuntimeRecord, EXTERNAL_CONNECTOR_KINDS};
    use serde_json::json;

    use super::*;

    fn find_channel<'a>(
        resp: &'a ConnectionsCapabilitiesResponse,
        id: &str,
    ) -> &'a ChannelCapabilities {
        resp.channels
            .iter()
            .find(|c| c.id == id)
            .unwrap_or_else(|| panic!("missing channel {id}"))
    }

    fn fake_record(kind: &str) -> ConnectorRuntimeRecord {
        ConnectorRuntimeRecord {
            id: "cap-check".to_string(),
            kind: kind.to_string(),
            label: "cap-check".to_string(),
            transport_mode: af_desk_db::default_transport_mode_for_kind(kind).to_string(),
            state: "disconnected".to_string(),
            vault_ref: None,
            config_nonsecret: json!({}),
            cursor: json!({}),
            allowlist: json!([]),
            bound_bot_count: 0,
            last_inbound_at: None,
            last_outbound_at: None,
            last_error: None,
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    #[test]
    fn capabilities_match_real_server_connector_contracts() {
        let resp = build_connections_capabilities(false);
        let ids: BTreeSet<&str> = resp.channels.iter().map(|c| c.id).collect();
        assert_eq!(ids.len(), CHANNEL_IDS.len());
        assert_eq!(resp.channels.len(), CHANNEL_IDS.len());

        for kind in EXTERNAL_CONNECTOR_KINDS {
            let channel_id = if kind == "imap_smtp" { "imap" } else { kind };
            let cap = find_channel(&resp, channel_id);
            assert_eq!(
                cap.can_receive,
                supports_receive(kind),
                "{channel_id} can_receive"
            );
            assert_eq!(
                cap.can_send_after_approval,
                supports_outbound_send(kind),
                "{channel_id} can_send_after_approval"
            );
            assert_eq!(
                cap.supports_auto_ingest,
                fake_record(kind).auto_receive().is_some(),
                "{channel_id} supports_auto_ingest"
            );
        }

        let gmail = find_channel(&resp, "gmail");
        assert!(gmail.can_receive);
        assert!(gmail.can_draft);
        assert!(gmail.can_send_after_approval);
        assert!(!gmail.supports_smtp);
        assert!(!gmail.read_only_mode);
        assert!(gmail.requires_desktop_setup);

        let imap = find_channel(&resp, "imap");
        assert!(imap.can_receive);
        assert!(!imap.can_draft);
        assert!(!imap.can_send_after_approval);
        assert!(!imap.supports_smtp);
        assert!(imap.read_only_mode);
        assert!(imap.requires_desktop_setup);
        assert!(!imap.supports_auto_ingest);

        for id in ["telegram", "slack", "discord", "whatsapp", "threads"] {
            let cap = find_channel(&resp, id);
            assert!(cap.can_receive, "{id}");
            assert!(cap.can_send_after_approval, "{id}");
            assert!(!cap.read_only_mode, "{id}");
        }

        for id in ["x", "linkedin"] {
            let cap = find_channel(&resp, id);
            assert!(!cap.can_receive, "{id}");
            assert!(cap.can_send_after_approval, "{id}");
            assert!(!cap.read_only_mode, "{id}");
        }

        let threads = find_channel(&resp, "threads");
        assert!(!threads.can_draft);
        assert!(threads.can_send_after_approval);
        assert!(!threads.read_only_mode);

        let webhook = find_channel(&resp, "webhook");
        assert!(webhook.can_receive);
        assert!(!webhook.can_send_after_approval);
        assert!(webhook.read_only_mode);

        let personal_mail = find_channel(&resp, "personal_mail");
        assert!(personal_mail.can_receive);
        assert!(personal_mail.can_draft);
        assert!(personal_mail.can_send_after_approval);
        assert!(!personal_mail.supports_smtp);

        let personal_calendar = find_channel(&resp, "personal_calendar");
        assert!(personal_calendar.can_receive);
        assert!(!personal_calendar.can_draft);
        assert!(personal_calendar.can_send_after_approval);
    }

    #[test]
    fn mcp_and_external_bot_defaults_are_fail_closed() {
        let resp = build_connections_capabilities(false);
        assert_eq!(
            resp.mcp.scope_modes,
            &["all_allowed_bots", "selected_bots_only"]
        );
        assert!(resp.mcp.desktop_only_install);

        assert!(!resp.external_bots.pairing_supported);
        assert!(resp.external_bots.opt_in_default_off);
        assert_eq!(
            resp.external_bots.fixed_security_locks,
            &["read_only", "no_tools", "no_host_access"]
        );
        assert!(resp.external_bots.one_click_revoke);
        assert_eq!(
            resp.external_bots.catalog,
            vec![
                ExternalBotCatalogEntry {
                    id: "muse_ai",
                    status: "planned",
                },
                ExternalBotCatalogEntry {
                    id: "pickle",
                    status: "planned",
                },
            ]
        );
    }

    #[test]
    fn external_bots_pairing_supported_reflects_enabled_state() {
        let disabled = build_connections_capabilities(false);
        assert!(!disabled.external_bots.pairing_supported);
        assert!(disabled.external_bots.opt_in_default_off);

        let enabled = build_connections_capabilities(true);
        assert!(enabled.external_bots.pairing_supported);
        assert!(enabled.external_bots.opt_in_default_off);
    }

    #[test]
    fn capabilities_json_uses_camel_case_and_no_secret_keys() {
        let raw = serde_json::to_value(build_connections_capabilities(false)).expect("serialize");
        let text = raw.to_string().to_ascii_lowercase();
        for forbidden in ["token", "secret", "password", "credential", "apikey"] {
            assert!(!text.contains(forbidden), "unexpected key {forbidden}");
        }
        assert!(raw["channels"].is_array());
        assert_eq!(raw["mcp"]["desktopOnlyInstall"], true);
        assert_eq!(raw["externalBots"]["optInDefaultOff"], true);
        assert!(raw.get("remoteRelay").is_none());
    }

    #[test]
    fn remote_relay_capability_reflects_live_state_and_scopes() {
        use crate::encrypted_remote_ingress::{
            RemoteRelayConnectionState, RemoteRelayStatusSnapshot,
        };

        let disabled_snap = RemoteRelayStatusSnapshot::disabled();
        let disabled = build_connections_capabilities_with_relay(false, Some(&disabled_snap));
        assert!(disabled.remote_relay.is_none());

        let connected_snap = RemoteRelayStatusSnapshot {
            enabled: true,
            connected: true,
            state: RemoteRelayConnectionState::Connected,
            active_sessions: 2,
            reconnect_count: 1,
            supports_host_mode: true,
            kr_only: true,
            last_error_code: None,
        };
        let connected = build_connections_capabilities_with_relay(false, Some(&connected_snap));
        let rr = connected.remote_relay.expect("remoteRelay present");
        assert!(rr.enabled);
        assert!(rr.connected);
        assert_eq!(rr.state, "connected");
        assert_eq!(rr.default_scope, "mobile:readonly");
        assert!(rr.read_only_default);
        assert!(rr.opt_in_default_off);
        assert!(rr.requires_verified_session);
        assert_eq!(rr.active_sessions, 2);
        assert!(rr.supports_host_mode);
        assert!(rr.kr_only);
        assert!(rr.last_error_code.is_none());

        let rejected_snap = RemoteRelayStatusSnapshot {
            enabled: true,
            connected: false,
            state: RemoteRelayConnectionState::Rejected,
            active_sessions: 0,
            reconnect_count: 0,
            supports_host_mode: true,
            kr_only: true,
            last_error_code: Some("unauthorized".to_owned()),
        };
        let rejected = build_connections_capabilities_with_relay(false, Some(&rejected_snap));
        let rr = rejected.remote_relay.expect("remoteRelay present");
        assert!(rr.enabled);
        assert!(!rr.connected);
        assert_eq!(rr.state, "rejected");
        assert_eq!(rr.last_error_code.as_deref(), Some("unauthorized"));
    }
}
