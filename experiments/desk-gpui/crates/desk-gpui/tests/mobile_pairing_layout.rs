use std::cell::RefCell;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use desk_protocol::{
    DeskClient, DeskConfig, MobilePairCandidate, MobilePairResponse, MobileScope, NetworkAddress,
    NetworkAddressKind, NetworkListeningMode, NetworkStatus, RemoteDevice, TailscaleActivePairing,
    TailscalePairResponse, TailscaleServeState, TailscaleStatus, TailscaleVpnProbe,
};
use gpui::{
    App, AppContext, Application, AvailableSpace, Bounds, Context, IntoElement, Pixels, Render,
    Styled, Window, WindowBounds, WindowOptions, canvas, point, px, size,
};

use crate::mobile_pairing_view::{
    IssuanceSource, MobilePairingCallbacks, MobilePairingMeasuredBounds, MobilePairingView,
    PairingIssuance, parse_rfc3339_unix_secs,
};
use crate::theme::{ThemeMode, ThemePalette};
use crate::ui_components::render_modal_scrim;

const VIEWPORTS: [(f32, f32); 3] = [(900.0, 640.0), (1024.0, 700.0), (1280.0, 800.0)];
const FIXED_EXPIRES_AT: &str = "2026-11-30T23:59:59.000Z";
const GOLDEN_TS_PAIR_URI: &str = "agentflow://pair?host=https%3A%2F%2Fmacbookpro.tail64535c.ts.net&code=afp_test_0123456789abcdef&env=env-test-1&version=0.1.0&scope=mobile%3Astandard&expiresAt=1796083199000";

fn fixed_live_now_secs() -> i64 {
    parse_rfc3339_unix_secs(FIXED_EXPIRES_AT).expect("fixed expiry") - 60
}

fn fixed_expired_now_secs() -> i64 {
    parse_rfc3339_unix_secs(FIXED_EXPIRES_AT).expect("fixed expiry") + 15
}

#[derive(Clone, Copy)]
enum Scenario {
    Empty,
    LocalLoopbackWarning,
    TailscaleHttpsDisabledWarning,
    FullTailscaleAndQr,
    FullTailscaleGuideExpanded,
    ReadonlyTailscaleQr,
    ExpiredTailscaleQr,
    PendingRequests,
    RemoteReadonly,
}

impl Scenario {
    fn label(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::LocalLoopbackWarning => "local_loopback_warning",
            Self::TailscaleHttpsDisabledWarning => "ts_https_disabled_warning",
            Self::FullTailscaleAndQr => "full_tailscale",
            Self::FullTailscaleGuideExpanded => "full_tailscale_guide_expanded",
            Self::ReadonlyTailscaleQr => "readonly_tailscale_qr",
            Self::ExpiredTailscaleQr => "expired_tailscale_qr",
            Self::PendingRequests => "pending_requests",
            Self::RemoteReadonly => "remote_readonly",
        }
    }

    fn shows_scannable_card(self) -> bool {
        matches!(
            self,
            Self::FullTailscaleAndQr
                | Self::FullTailscaleGuideExpanded
                | Self::ReadonlyTailscaleQr
                | Self::ExpiredTailscaleQr
        )
    }

    fn expects_expired(self) -> bool {
        matches!(self, Self::ExpiredTailscaleQr)
    }

    fn expected_scope_caption(self) -> &'static str {
        match self {
            Self::ReadonlyTailscaleQr => "이 휴대폰에서 조회만 할 수 있어요",
            _ => "이 휴대폰에서 조회·승인할 수 있어요",
        }
    }
}

fn noop_callbacks() -> MobilePairingCallbacks {
    MobilePairingCallbacks {
        on_refresh: Arc::new(|| {}),
        on_issue_mobile_pair: Arc::new(|_| {}),
        on_toggle_tailscale: Arc::new(|_| {}),
        on_issue_tailscale_pair: Arc::new(|_| {}),
        on_revoke_device: Arc::new(|_| {}),
        on_revoke_all_devices: Arc::new(|| {}),
        on_close: Arc::new(|| {}),
    }
}

fn sample_devices() -> Vec<RemoteDevice> {
    vec![
        RemoteDevice {
            id: "dev-iphone-1".to_string(),
            label: "Mozilla/5.0 (iPhone; CPU iPhone OS 19_1 like Mac OS X) Safari/605.1.15"
                .to_string(),
            platform: Some("ios".to_string()),
            scope: Some("mobile:standard".to_string()),
            bound_host: Some("127.0.0.1:4317".to_string()),
            address: Some("192.168.1.44".to_string()),
            created_at: "2026-11-28T10:00:00.000Z".to_string(),
            last_seen_at: "2026-11-30T08:40:00.000Z".to_string(),
            expires_at: "2026-12-28T10:00:00.000Z".to_string(),
            current: true,
            biometric_key_registered: true,
        },
        RemoteDevice {
            id: "dev-android-2".to_string(),
            label: "Pixel 9 Pro Fold AgentFlow Mobile Client With Extra Long Device Name"
                .to_string(),
            platform: Some("android".to_string()),
            scope: Some("mobile:readonly".to_string()),
            bound_host: Some("agentflow.tailnet.ts.net".to_string()),
            address: Some("tailscale-serve".to_string()),
            created_at: "2026-11-25T10:00:00.000Z".to_string(),
            last_seen_at: "2026-11-30T08:10:00.000Z".to_string(),
            expires_at: "2026-12-25T10:00:00.000Z".to_string(),
            current: false,
            biometric_key_registered: false,
        },
    ]
}

fn build_view_for_scenario(
    cx: &mut App,
    theme_mode: ThemeMode,
    scenario: Scenario,
    observer: Rc<dyn Fn(MobilePairingMeasuredBounds)>,
) -> gpui::Entity<MobilePairingView> {
    cx.new(|cx| {
        let mut view = MobilePairingView::new(cx, noop_callbacks());
        view.theme_mode = theme_mode;
        view.now_override_secs = Some(match scenario {
            Scenario::ExpiredTailscaleQr => fixed_expired_now_secs(),
            _ => fixed_live_now_secs(),
        });
        view.layout_observer = Some(observer);

        match scenario {
            Scenario::Empty => {
                view.apply_network_state(
                    NetworkStatus {
                        enabled: false,
                        password_set: false,
                        password_set_at: None,
                        listening: NetworkListeningMode::Loopback,
                        port: 4317,
                        addresses: Vec::new(),
                        candidates: Vec::new(),
                        devices: Vec::new(),
                        remote: false,
                    },
                    Some(TailscaleStatus {
                        feature_enabled: false,
                        available: Some(false),
                        ..TailscaleStatus::default()
                    }),
                    None,
                    None,
                    cx,
                );
            }
            Scenario::LocalLoopbackWarning => {
                view.apply_network_state(
                    NetworkStatus {
                        enabled: true,
                        password_set: true,
                        password_set_at: Some("2026-11-29T00:00:00.000Z".to_string()),
                        listening: NetworkListeningMode::Network,
                        port: 4317,
                        addresses: vec![
                            NetworkAddress {
                                kind: NetworkAddressKind::Local,
                                label: "이 컴퓨터".to_string(),
                                interface_name: None,
                                host: "127.0.0.1".to_string(),
                                url: "http://127.0.0.1:4317".to_string(),
                            },
                            NetworkAddress {
                                kind: NetworkAddressKind::Lan,
                                label: "Wi-Fi".to_string(),
                                interface_name: Some("en0".to_string()),
                                host: "192.168.1.20".to_string(),
                                url: "http://192.168.1.20:4317".to_string(),
                            },
                        ],
                        candidates: Vec::new(),
                        devices: sample_devices(),
                        remote: false,
                    },
                    Some(TailscaleStatus {
                        feature_enabled: true,
                        available: Some(false),
                        ..TailscaleStatus::default()
                    }),
                    None,
                    Some(TailscaleVpnProbe {
                        installed: false,
                        connected: false,
                        running: Some(false),
                        available: Some(false),
                        backend_state: "NotInstalled".to_string(),
                        ..TailscaleVpnProbe::default()
                    }),
                    cx,
                );
                view.apply_mobile_pair(
                    Ok(MobilePairResponse {
                        recommended_base_url: "http://127.0.0.1:4317".to_string(),
                        pair_uri: "agentflow://pair?host=http%3A%2F%2F127.0.0.1%3A4317&code=afp_0123456789abcdef0123456789abcdef&env=env-local&version=0.7.10".to_string(),
                        code: "afp_0123456789abcdef0123456789abcdef".to_string(),
                        expires_at: FIXED_EXPIRES_AT.to_string(),
                        environment_id: "env-local".to_string(),
                        loopback_only: Some(true),
                        tailscale_https_enabled: Some(false),
                        tailscale_dns_name: None,
                        candidates: vec![MobilePairCandidate {
                            kind: "local".to_string(),
                            base_url: "http://127.0.0.1:4317".to_string(),
                        }],
                        ..MobilePairResponse::default()
                    }),
                    cx,
                );
                assert!(
                    matches!(view.active_issuance, Some(PairingIssuance::LoopbackOnly(_))),
                    "loopback mobile_pair must not produce a scannable phone QR"
                );
            }
            Scenario::TailscaleHttpsDisabledWarning => {
                view.apply_network_state(
                    NetworkStatus {
                        enabled: false,
                        password_set: false,
                        password_set_at: None,
                        listening: NetworkListeningMode::Loopback,
                        port: 4317,
                        addresses: Vec::new(),
                        candidates: Vec::new(),
                        devices: Vec::new(),
                        remote: false,
                    },
                    Some(TailscaleStatus {
                        feature_enabled: true,
                        available: Some(true),
                        enabled: false,
                        host: Some("agentflow.tailnet.ts.net".to_string()),
                        dns_name: Some("agentflow.tailnet.ts.net".to_string()),
                        magic_dns_name: Some("agentflow.tailnet.ts.net".to_string()),
                        https_serve_enabled: Some(false),
                        ..TailscaleStatus::default()
                    }),
                    None,
                    Some(TailscaleVpnProbe {
                        installed: true,
                        connected: true,
                        running: Some(true),
                        available: Some(true),
                        host: Some("agentflow.tailnet.ts.net".to_string()),
                        dns_name: Some("agentflow.tailnet.ts.net".to_string()),
                        backend_state: "Running".to_string(),
                        magic_dns_name: Some("agentflow.tailnet.ts.net".to_string()),
                        tailscale_ipv4: Some("100.101.102.103".to_string()),
                        tailscale_ips: vec!["100.101.102.103".to_string()],
                        tailnet_name: Some("team.tailnet".to_string()),
                        https_serve_enabled: false,
                        peer_count: 2,
                        online_peer_count: 1,
                        ..TailscaleVpnProbe::default()
                    }),
                    cx,
                );
                view.apply_mobile_pair(
                    Ok(MobilePairResponse {
                        recommended_base_url: "http://127.0.0.1:4317".to_string(),
                        pair_uri: "agentflow://pair?host=http%3A%2F%2F127.0.0.1%3A4317&code=afp_local_only&env=env-local&version=0.7.10".to_string(),
                        code: "afp_local_only".to_string(),
                        expires_at: FIXED_EXPIRES_AT.to_string(),
                        environment_id: "env-local".to_string(),
                        loopback_only: Some(true),
                        tailscale_https_enabled: Some(false),
                        tailscale_dns_name: Some("agentflow.tailnet.ts.net".to_string()),
                        candidates: vec![MobilePairCandidate {
                            kind: "local".to_string(),
                            base_url: "http://127.0.0.1:4317".to_string(),
                        }],
                        ..MobilePairResponse::default()
                    }),
                    cx,
                );
                assert!(matches!(view.active_issuance, Some(PairingIssuance::LoopbackOnly(_))));
            }
            Scenario::FullTailscaleAndQr
            | Scenario::FullTailscaleGuideExpanded
            | Scenario::ReadonlyTailscaleQr
            | Scenario::ExpiredTailscaleQr => {
                if matches!(scenario, Scenario::FullTailscaleGuideExpanded) {
                    view.setup_guide_expanded_when_enabled = true;
                }
                let toggle_gen = view.begin_tailscale_toggle(true, cx);
                view.apply_network_state(
                    NetworkStatus {
                        enabled: true,
                        password_set: true,
                        password_set_at: Some("2026-11-29T00:00:00.000Z".to_string()),
                        listening: NetworkListeningMode::Network,
                        port: 4317,
                        addresses: vec![
                            NetworkAddress {
                                kind: NetworkAddressKind::Local,
                                label: "이 컴퓨터".to_string(),
                                interface_name: None,
                                host: "127.0.0.1".to_string(),
                                url: "http://127.0.0.1:4317".to_string(),
                            },
                            NetworkAddress {
                                kind: NetworkAddressKind::Lan,
                                label: "Wi-Fi".to_string(),
                                interface_name: Some("en0".to_string()),
                                host: "192.168.1.20".to_string(),
                                url: "http://192.168.1.20:4317".to_string(),
                            },
                            NetworkAddress {
                                kind: NetworkAddressKind::Vpn,
                                label: "Tailscale".to_string(),
                                interface_name: Some("utun4".to_string()),
                                host: "100.101.102.103".to_string(),
                                url: "http://100.101.102.103:4317".to_string(),
                            },
                        ],
                        candidates: Vec::new(),
                        devices: sample_devices(),
                        remote: false,
                    },
                    Some(TailscaleStatus {
                        feature_enabled: true,
                        available: Some(true),
                        ok: Some(true),
                        state: TailscaleServeState::PairingOpen,
                        enabled: true,
                        host: Some("macbookpro.tail64535c.ts.net".to_string()),
                        dns_name: Some("macbookpro.tail64535c.ts.net".to_string()),
                        magic_dns_name: Some("macbookpro.tail64535c.ts.net".to_string()),
                        serve_port: 443,
                        base_url: Some("https://macbookpro.tail64535c.ts.net".to_string()),
                        ts_ingress_port: Some(4319),
                        tailscale_ips: vec!["100.101.102.103".to_string()],
                        https_serve_enabled: Some(true),
                        active_pairing: None,
                        active_pairings: None,
                        paired_device_count: 1,
                        last_error: None,
                        error_code: None,
                        error_message: None,
                    }),
                    None,
                    Some(TailscaleVpnProbe {
                        installed: true,
                        connected: true,
                        running: Some(true),
                        available: Some(true),
                        host: Some("macbookpro.tail64535c.ts.net".to_string()),
                        dns_name: Some("macbookpro.tail64535c.ts.net".to_string()),
                        backend_state: "Running".to_string(),
                        magic_dns_name: Some("macbookpro.tail64535c.ts.net".to_string()),
                        tailscale_ipv4: Some("100.101.102.103".to_string()),
                        tailscale_ips: vec!["100.101.102.103".to_string()],
                        tailnet_name: Some("team.tailnet".to_string()),
                        https_serve_enabled: true,
                        peer_count: 5,
                        online_peer_count: 3,
                        error: None,
                        error_code: None,
                        error_message: None,
                    }),
                    cx,
                );
                let local_gen = view.begin_local_pair_request(cx);
                view.apply_mobile_pair_with_gen(
                    local_gen,
                    MobileScope::MobileStandard,
                    Ok(MobilePairResponse {
                        recommended_base_url: "https://macbookpro.tail64535c.ts.net".to_string(),
                        pair_uri: "agentflow://pair?host=https%3A%2F%2Fmacbookpro.tail64535c.ts.net&code=afp_ts_main_qr&env=env-test-1&version=0.1.0&scope=mobile%3Astandard&expiresAt=1796083199000".to_string(),
                        code: "afp_ts_main_qr".to_string(),
                        expires_at: FIXED_EXPIRES_AT.to_string(),
                        environment_id: "env-test-1".to_string(),
                        loopback_only: Some(false),
                        tailscale_https_enabled: Some(true),
                        tailscale_dns_name: Some("macbookpro.tail64535c.ts.net".to_string()),
                        candidates: vec![
                            MobilePairCandidate {
                                kind: "tailscale_serve".to_string(),
                                base_url: "https://macbookpro.tail64535c.ts.net".to_string(),
                            },
                            MobilePairCandidate {
                                kind: "local".to_string(),
                                base_url: "http://127.0.0.1:4317".to_string(),
                            },
                        ],
                        ..MobilePairResponse::default()
                    }),
                    cx,
                );
                assert!(
                    matches!(
                        &view.active_issuance,
                        Some(PairingIssuance::Scannable(active)) if active.source == IssuanceSource::Local
                    ),
                    "active https://*.ts.net mobile_pair must produce scannable QR"
                );
                let (pair_uri, expected_scope, expected_sas) =
                    if matches!(scenario, Scenario::ReadonlyTailscaleQr) {
                        (
                            GOLDEN_TS_PAIR_URI.replace("mobile%3Astandard", "mobile%3Areadonly"),
                            MobileScope::MobileReadonly,
                            "6E7 \u{2014} 97F",
                        )
                    } else {
                        (
                            GOLDEN_TS_PAIR_URI.to_string(),
                            MobileScope::MobileStandard,
                            "9ED \u{2014} CA4",
                        )
                    };
                let ts_gen = view.begin_tailscale_pair_request(cx);
                assert!(ts_gen > toggle_gen);
                view.apply_tailscale_pair_with_gen(
                    ts_gen,
                    Ok(TailscalePairResponse {
                        pair_id: "pair-ts-1".to_string(),
                        code: "afp_test_0123456789abcdef".to_string(),
                        qr_uri: "afdesk-pair://v1?url=https%3A%2F%2Fmacbookpro.tail64535c.ts.net&code=afp_test_0123456789abcdef&env=env-test-1&scope=mobile%3Astandard".to_string(),
                        pair_uri: Some(pair_uri.clone()),
                        base_url: Some("https://macbookpro.tail64535c.ts.net".to_string()),
                        scope: expected_scope,
                        host: "macbookpro.tail64535c.ts.net".to_string(),
                        expires_at: FIXED_EXPIRES_AT.to_string(),
                        ok: Some(true),
                        enabled: Some(true),
                        ..TailscalePairResponse::default()
                    }),
                    cx,
                );
                assert!(
                    matches!(
                        &view.active_issuance,
                        Some(PairingIssuance::Scannable(active))
                            if active.source == IssuanceSource::Tailscale
                                && active.pair_uri == pair_uri
                                && active.scope == expected_scope
                                && active.verification_code == expected_sas
                                && !active.is_expired(fixed_live_now_secs())
                    ),
                    "Tailscale QR must replace the earlier local issuance with expected SAS"
                );
            }
            Scenario::PendingRequests => {
                let net = NetworkStatus {
                    enabled: true,
                    password_set: true,
                    password_set_at: Some("2026-11-29T00:00:00.000Z".to_string()),
                    listening: NetworkListeningMode::Network,
                    port: 4317,
                    addresses: Vec::new(),
                    candidates: Vec::new(),
                    devices: sample_devices(),
                    remote: false,
                };
                let before_devices = net.devices.len();
                let dismissed_ts = TailscaleStatus {
                    state: TailscaleServeState::PairingOpen,
                    active_pairing: Some(TailscaleActivePairing {
                        pair_id: "req-dismissed".to_string(),
                        scope: MobileScope::MobileReadonly,
                        expires_at: FIXED_EXPIRES_AT.to_string(),
                    }),
                    ..Default::default()
                };
                view.apply_network_state_with_gen(
                    1,
                    net.clone(),
                    Some(dismissed_ts.clone()),
                    None,
                    None,
                    cx,
                );
                assert_eq!(view.pending_requests.len(), 1);
                assert!(view.dismiss_pending_request("req-dismissed", cx));
                assert!(view.pending_requests.is_empty());
                assert_eq!(view.network.devices.len(), before_devices);

                view.apply_network_state_with_gen(
                    2,
                    net.clone(),
                    Some(dismissed_ts.clone()),
                    None,
                    None,
                    cx,
                );
                assert!(view.pending_requests.is_empty());

                view.on_connection_generation_changed(cx);
                let live_ts = TailscaleStatus {
                    state: TailscaleServeState::PairingOpen,
                    active_pairing: Some(TailscaleActivePairing {
                        pair_id: "req-iphone".to_string(),
                        scope: MobileScope::MobileStandard,
                        expires_at: FIXED_EXPIRES_AT.to_string(),
                    }),
                    ..Default::default()
                };
                view.apply_network_state_with_gen(3, net.clone(), Some(live_ts), None, None, cx);
                assert_eq!(view.pending_requests.len(), 1);
                assert_eq!(view.pending_requests[0].id, "req-iphone");

                let stale_ts = TailscaleStatus {
                    state: TailscaleServeState::PairingOpen,
                    active_pairing: Some(TailscaleActivePairing {
                        pair_id: "req-stale".to_string(),
                        scope: MobileScope::MobileReadonly,
                        expires_at: FIXED_EXPIRES_AT.to_string(),
                    }),
                    ..Default::default()
                };
                view.apply_network_state_with_gen(2, net, Some(stale_ts), None, None, cx);
                assert_eq!(view.pending_requests.len(), 1);
                assert_eq!(view.pending_requests[0].id, "req-iphone");
            }
            Scenario::RemoteReadonly => {
                view.apply_network_state_with_gen(
                    1,
                    NetworkStatus {
                        enabled: false,
                        password_set: false,
                        password_set_at: None,
                        listening: NetworkListeningMode::Network,
                        port: 4317,
                        addresses: vec![
                            NetworkAddress {
                                kind: NetworkAddressKind::Local,
                                label: "이 컴퓨터".to_string(),
                                interface_name: None,
                                host: "127.0.0.1".to_string(),
                                url: "http://127.0.0.1:4317".to_string(),
                            },
                            NetworkAddress {
                                kind: NetworkAddressKind::Vpn,
                                label: "Tailscale Serve".to_string(),
                                interface_name: Some("tailscale".to_string()),
                                host: "macbookpro.tail64535c.ts.net".to_string(),
                                url: "https://macbookpro.tail64535c.ts.net".to_string(),
                            },
                        ],
                        candidates: Vec::new(),
                        devices: sample_devices(),
                        remote: true,
                    },
                    Some(TailscaleStatus {
                        state: TailscaleServeState::PairingOpen,
                        active_pairing: Some(TailscaleActivePairing {
                            pair_id: "req-readonly".to_string(),
                            scope: MobileScope::MobileReadonly,
                            expires_at: FIXED_EXPIRES_AT.to_string(),
                        }),
                        ..Default::default()
                    }),
                    None,
                    None,
                    cx,
                );
                assert!(!view.dismiss_pending_request("req-readonly", cx));
                assert_eq!(view.pending_requests.len(), 1);
            }
        }
        view
    })
}

fn measure_case(
    window: &mut Window,
    cx: &mut App,
    viewport_w: f32,
    viewport_h: f32,
    theme_mode: ThemeMode,
    scenario: Scenario,
) -> Result<(), String> {
    let palette = ThemePalette::for_mode(theme_mode);
    let modal_bounds_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
    let inner_bounds_slot: Rc<RefCell<Option<MobilePairingMeasuredBounds>>> =
        Rc::new(RefCell::new(None));

    let inner_capture = Rc::clone(&inner_bounds_slot);
    let view = build_view_for_scenario(
        cx,
        theme_mode,
        scenario,
        Rc::new(move |measured| {
            *inner_capture.borrow_mut() = Some(measured);
        }),
    );

    let modal_capture = Rc::clone(&modal_bounds_slot);
    let mut root = render_modal_scrim(palette, view)
        .on_children_prepainted(move |children, _, _| {
            if let Some(first) = children.first().copied() {
                *modal_capture.borrow_mut() = Some(first);
            }
        })
        .into_any_element();

    let available = size(
        AvailableSpace::Definite(px(viewport_w)),
        AvailableSpace::Definite(px(viewport_h)),
    );
    root.prepaint_as_root(point(px(0.0), px(0.0)), available, window, cx);

    let modal = modal_bounds_slot
        .borrow()
        .ok_or_else(|| "modal bounds were not captured".to_string())?;
    let inner = inner_bounds_slot
        .borrow()
        .clone()
        .ok_or_else(|| "inner bounds were not captured".to_string())?;

    let modal_left = f32::from(modal.left());
    let modal_right = f32::from(modal.right());
    let modal_top = f32::from(modal.top());
    let modal_bottom = f32::from(modal.bottom());
    let modal_w = f32::from(modal.size.width);
    let modal_h = f32::from(modal.size.height);

    let tag = format!(
        "{:?}/{}@{:.0}x{:.0}",
        theme_mode,
        scenario.label(),
        viewport_w,
        viewport_h
    );

    if modal_left < 23.5 || modal_right > viewport_w - 23.5 {
        return Err(format!(
            "{tag}: horizontal modal overflow [{modal_left:.1}..{modal_right:.1}] vs viewport {viewport_w:.1}"
        ));
    }
    if modal_top < 23.5 || modal_bottom > viewport_h - 23.5 {
        return Err(format!(
            "{tag}: vertical modal overflow [{modal_top:.1}..{modal_bottom:.1}] vs viewport {viewport_h:.1}"
        ));
    }
    if modal_w > 760.5 {
        return Err(format!(
            "{tag}: modal width {modal_w:.1} exceeded max_w 760"
        ));
    }

    if inner.modal_children.len() != 2 {
        return Err(format!(
            "{tag}: expected 2 modal children (header + scroll), got {}",
            inner.modal_children.len()
        ));
    }
    let header = inner.modal_children[0];
    let scroll_vp = inner.modal_children[1];
    if f32::from(header.bottom()) > f32::from(scroll_vp.top()) + 0.5 {
        return Err(format!(
            "{tag}: header bottom {:.1} overlaps scroll top {:.1}",
            f32::from(header.bottom()),
            f32::from(scroll_vp.top())
        ));
    }
    if f32::from(scroll_vp.bottom()) > modal_bottom + 0.5 {
        return Err(format!(
            "{tag}: scroll viewport bottom {:.1} exceeds modal bottom {:.1}",
            f32::from(scroll_vp.bottom()),
            modal_bottom
        ));
    }

    let body = *inner
        .scroll_children
        .first()
        .ok_or_else(|| format!("{tag}: missing body_col inside scroll viewport"))?;
    let body_left = f32::from(body.left());
    let body_right = f32::from(body.right());
    let body_top = f32::from(body.top());
    let body_bottom = f32::from(body.bottom());

    if inner.body_sections.is_empty() {
        return Err(format!("{tag}: body_sections empty"));
    }

    for (ix, sec) in inner.body_sections.iter().enumerate() {
        let sec_left = f32::from(sec.left());
        let sec_right = f32::from(sec.right());
        if sec_left < body_left + 19.0 - 0.5 || sec_right > body_right - 19.0 + 0.5 {
            return Err(format!(
                "{tag}: section[{ix}] clipped horizontally [{sec_left:.1}..{sec_right:.1}] inside body [{body_left:.1}..{body_right:.1}]"
            ));
        }
    }

    let first_sec = inner.body_sections.first().expect("first");
    let last_sec = inner.body_sections.last().expect("last");
    let top_pad = f32::from(first_sec.top()) - body_top;
    let bottom_pad = body_bottom - f32::from(last_sec.bottom());
    let pad_delta = (top_pad - bottom_pad).abs();
    if pad_delta > 1.5 {
        return Err(format!(
            "{tag}: asymmetric vertical padding top={top_pad:.1} bottom={bottom_pad:.1} (delta={pad_delta:.1} > 1.5)"
        ));
    }

    let caption_box = inner
        .scope_caption_bounds
        .ok_or_else(|| format!("{tag}: scope_caption_bounds was not captured"))?;
    if f32::from(caption_box.size.width) < 60.0
        || !(10.0..=44.0).contains(&f32::from(caption_box.size.height))
    {
        return Err(format!(
            "{tag}: scope caption box invalid {:.1}x{:.1}",
            f32::from(caption_box.size.width),
            f32::from(caption_box.size.height)
        ));
    }
    let actual_caption = inner
        .rendered_scope_caption
        .as_deref()
        .ok_or_else(|| format!("{tag}: rendered_scope_caption was not captured"))?;
    if actual_caption != scenario.expected_scope_caption() {
        return Err(format!(
            "{tag}: expected scope caption {:?}, got {:?}",
            scenario.expected_scope_caption(),
            actual_caption
        ));
    }

    if scenario.shows_scannable_card() {
        if scenario.expects_expired() {
            if inner.qr_canvas_bounds.is_some() {
                return Err(format!(
                    "{tag}: expired scenario must not render active QR canvas"
                ));
            }
            let exp_box = inner.expired_notice_bounds.ok_or_else(|| {
                format!("{tag}: expired scenario must render expired QR placeholder")
            })?;
            let w = f32::from(exp_box.size.width);
            let h = f32::from(exp_box.size.height);
            let left = f32::from(exp_box.left());
            let right = f32::from(exp_box.right());
            if w < 160.0 || h < 160.0 {
                return Err(format!(
                    "{tag}: expired placeholder too small {w:.1}x{h:.1}"
                ));
            }
            if left < body_left + 19.0 - 0.5 || right > body_right - 19.0 + 0.5 {
                return Err(format!(
                    "{tag}: expired placeholder clipped [{left:.1}..{right:.1}] inside body [{body_left:.1}..{body_right:.1}]"
                ));
            }
        } else {
            if inner.expired_notice_bounds.is_some() {
                return Err(format!(
                    "{tag}: live scenario must not render expired QR placeholder"
                ));
            }
            let qr_box = inner
                .qr_canvas_bounds
                .ok_or_else(|| format!("{tag}: live scenario must render active QR canvas"))?;
            let w = f32::from(qr_box.size.width);
            let h = f32::from(qr_box.size.height);
            let left = f32::from(qr_box.left());
            let right = f32::from(qr_box.right());
            if w < 160.0 || h < 160.0 {
                return Err(format!("{tag}: QR canvas too small {w:.1}x{h:.1}"));
            }
            if left < body_left + 19.0 - 0.5 || right > body_right - 19.0 + 0.5 {
                return Err(format!(
                    "{tag}: QR canvas clipped [{left:.1}..{right:.1}] inside body [{body_left:.1}..{body_right:.1}]"
                ));
            }
        }
        if inner.sas_row_children.len() != 2 {
            return Err(format!(
                "{tag}: expected 2 SAS row children (label + 9ED — CA4), got {}",
                inner.sas_row_children.len()
            ));
        }
        for (ix, child) in inner.sas_row_children.iter().enumerate() {
            let w = f32::from(child.size.width);
            let h = f32::from(child.size.height);
            let left = f32::from(child.left());
            let right = f32::from(child.right());
            if w < 28.0 || h <= 0.0 || h > 44.0 {
                return Err(format!(
                    "{tag}: SAS row child[{ix}] invalid/crushed box {w:.1}x{h:.1}"
                ));
            }
            if left < body_left + 19.0 - 0.5 || right > body_right - 19.0 + 0.5 {
                return Err(format!(
                    "{tag}: SAS row child[{ix}] clipped [{left:.1}..{right:.1}] inside body [{body_left:.1}..{body_right:.1}]"
                ));
            }
        }
        if inner.issuance_action_buttons.len() != 3 {
            return Err(format!(
                "{tag}: expected 3 issuance action buttons, got {}",
                inner.issuance_action_buttons.len()
            ));
        }
        for (ix, btn) in inner.issuance_action_buttons.iter().enumerate() {
            let w = f32::from(btn.size.width);
            let h = f32::from(btn.size.height);
            let left = f32::from(btn.left());
            let right = f32::from(btn.right());
            if w < 28.0 || !(16.0..=44.0).contains(&h) {
                return Err(format!(
                    "{tag}: issuance action button[{ix}] invalid box {w:.1}x{h:.1}"
                ));
            }
            if left < body_left + 19.0 - 0.5 || right > body_right - 19.0 + 0.5 {
                return Err(format!(
                    "{tag}: issuance action button[{ix}] clipped [{left:.1}..{right:.1}] inside body [{body_left:.1}..{body_right:.1}]"
                ));
            }
        }
    }

    println!(
        "PASS {tag}: modal={modal_w:.0}x{modal_h:.0} header_h={:.0} vp_h={:.0} body_h={:.0} pad=({top_pad:.1}/{bottom_pad:.1}) sections={}",
        f32::from(header.size.height),
        f32::from(scroll_vp.size.height),
        f32::from(body.size.height),
        inner.body_sections.len()
    );
    Ok(())
}

fn run_viewport_checks(
    viewport_w: f32,
    viewport_h: f32,
    window: &mut Window,
    cx: &mut App,
) -> Vec<String> {
    let mut failures = Vec::new();
    let themes = [ThemeMode::Dark, ThemeMode::Light];
    let scenarios = [
        Scenario::Empty,
        Scenario::LocalLoopbackWarning,
        Scenario::TailscaleHttpsDisabledWarning,
        Scenario::FullTailscaleAndQr,
        Scenario::FullTailscaleGuideExpanded,
        Scenario::ReadonlyTailscaleQr,
        Scenario::ExpiredTailscaleQr,
        Scenario::PendingRequests,
        Scenario::RemoteReadonly,
    ];
    for mode in themes {
        for scenario in scenarios {
            if let Err(err) = measure_case(window, cx, viewport_w, viewport_h, mode, scenario) {
                failures.push(err);
            }
        }
    }
    failures
}

fn finish_if_all_done(
    remaining_windows: &Rc<RefCell<usize>>,
    all_failures: &Rc<RefCell<Vec<String>>>,
) {
    let mut left = remaining_windows.borrow_mut();
    *left = left.saturating_sub(1);
    if *left == 0 {
        let failures = all_failures.borrow();
        if failures.is_empty() {
            println!(
                "mobile_pairing_layout: all 42 CoreText/Taffy checks and real Tailscale-enable click path passed"
            );
            std::process::exit(0);
        } else {
            for failure in failures.iter() {
                eprintln!("FAIL: {failure}");
            }
            std::process::exit(1);
        }
    }
}

struct ProbeRoot {
    viewport_w: f32,
    viewport_h: f32,
    remaining_windows: Rc<RefCell<usize>>,
    all_failures: Rc<RefCell<Vec<String>>>,
}

impl Render for ProbeRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let viewport_w = self.viewport_w;
        let viewport_h = self.viewport_h;
        let remaining = Rc::clone(&self.remaining_windows);
        let all_failures = Rc::clone(&self.all_failures);
        canvas(
            move |_bounds, window, cx| {
                let outcome = catch_unwind(AssertUnwindSafe(|| {
                    run_viewport_checks(viewport_w, viewport_h, window, cx)
                }));
                match outcome {
                    Ok(failures) => {
                        all_failures.borrow_mut().extend(failures);
                    }
                    Err(_) => {
                        all_failures.borrow_mut().push(format!(
                            "panic during layout measurement at {viewport_w}x{viewport_h}"
                        ));
                    }
                }
                finish_if_all_done(&remaining, &all_failures);
            },
            |_, _, _, _| {},
        )
        .size_full()
    }
}

struct ClickProbeRoot {
    view: gpui::Entity<MobilePairingView>,
    toggle_calls: Arc<Mutex<Vec<(bool, MobileScope, u64)>>>,
    measured: Rc<RefCell<Option<MobilePairingMeasuredBounds>>>,
    dispatched: bool,
    remaining_windows: Rc<RefCell<usize>>,
    all_failures: Rc<RefCell<Vec<String>>>,
}

impl ClickProbeRoot {
    fn verify_clicked_toggle(&self, cx: &mut Context<Self>) -> Result<(), String> {
        let measured = self
            .measured
            .borrow()
            .clone()
            .ok_or_else(|| "ClickProbeRoot bounds were not captured".to_string())?;
        let btn_bounds = measured
            .tailscale_toggle_btn_bounds
            .ok_or_else(|| "tailscale-toggle-btn bounds were not captured".to_string())?;
        if f32::from(btn_bounds.size.width) < 28.0 || f32::from(btn_bounds.size.height) < 16.0 {
            return Err(format!(
                "tailscale-toggle-btn bounds invalid: {:.1}x{:.1}",
                f32::from(btn_bounds.size.width),
                f32::from(btn_bounds.size.height)
            ));
        }
        let click_handler = measured
            .tailscale_toggle_click
            .ok_or_else(|| "tailscale-toggle-btn click handler was not captured".to_string())?;

        self.view.update(cx, |view, cx| click_handler(view, cx));

        let calls = self.toggle_calls.lock().expect("toggle calls").clone();
        let (enabled_arg, scope_arg, req_gen) = calls
            .last()
            .copied()
            .ok_or_else(|| "real tailscale-toggle-btn click did not invoke callback".to_string())?;
        if !enabled_arg || scope_arg != MobileScope::MobileStandard || req_gen < 2 {
            return Err(format!(
                "unexpected tailscale-toggle-btn args: enabled={enabled_arg} scope={scope_arg:?} req_gen={req_gen}"
            ));
        }

        let stale_gen = req_gen - 1;
        self.view.update(cx, |view, cx| {
            view.apply_tailscale_pair_with_gen(
                stale_gen,
                Ok(TailscalePairResponse {
                    pair_id: "pair-stale".to_string(),
                    code: "afp_stale".to_string(),
                    pair_uri: Some(GOLDEN_TS_PAIR_URI.to_string()),
                    scope: MobileScope::MobileStandard,
                    host: "macbookpro.tail64535c.ts.net".to_string(),
                    expires_at: FIXED_EXPIRES_AT.to_string(),
                    ok: Some(true),
                    enabled: Some(true),
                    ..TailscalePairResponse::default()
                }),
                cx,
            );
        });
        if self.view.read(cx).active_issuance.is_some() {
            return Err("stale req_gen Tailscale QR was not rejected".to_string());
        }

        self.view.update(cx, |view, cx| {
            view.apply_tailscale_status_with_gen(
                req_gen,
                true,
                Ok(TailscaleStatus {
                    feature_enabled: true,
                    available: Some(true),
                    ok: Some(true),
                    state: TailscaleServeState::ServeReady,
                    enabled: true,
                    base_url: Some("https://macbookpro.tail64535c.ts.net".to_string()),
                    ..TailscaleStatus::default()
                }),
                cx,
            );
            view.apply_tailscale_pair_with_gen(
                req_gen,
                Ok(TailscalePairResponse {
                    pair_id: "pair-enable".to_string(),
                    code: "afp_test_0123456789abcdef".to_string(),
                    pair_uri: Some(GOLDEN_TS_PAIR_URI.to_string()),
                    scope: MobileScope::MobileStandard,
                    host: "macbookpro.tail64535c.ts.net".to_string(),
                    expires_at: FIXED_EXPIRES_AT.to_string(),
                    ok: Some(true),
                    enabled: Some(true),
                    ..TailscalePairResponse::default()
                }),
                cx,
            );
        });
        match &self.view.read(cx).active_issuance {
            Some(PairingIssuance::Scannable(active))
                if active.source == IssuanceSource::Tailscale
                    && active.verification_code == "9ED \u{2014} CA4"
                    && active.pair_uri == GOLDEN_TS_PAIR_URI =>
            {
                Ok(())
            }
            other => Err(format!(
                "real tailscale-toggle-btn click did not retain auto-issued QR: {other:?}"
            )),
        }
    }
}

struct SimJourneyRoot {
    remaining_windows: Rc<RefCell<usize>>,
    all_failures: Rc<RefCell<Vec<String>>>,
}

impl Render for SimJourneyRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let remaining = Rc::clone(&self.remaining_windows);
        let all_failures = Rc::clone(&self.all_failures);
        canvas(
            move |_bounds, window, cx| {
                let outcome = catch_unwind(AssertUnwindSafe(|| {
                    run_real_server_simulator_and_tailscale_journey(window, cx)
                }));
                match outcome {
                    Ok(None) => {}
                    Ok(Some(err)) => {
                        all_failures.borrow_mut().push(err);
                    }
                    Err(_) => {
                        all_failures.borrow_mut().push(
                            "panic during real-server simulator & tailscale journey".to_string(),
                        );
                    }
                }
                finish_if_all_done(&remaining, &all_failures);
            },
            |_, _, _, _| {},
        )
        .size_full()
    }
}

fn run_real_server_simulator_and_tailscale_journey(
    window: &mut Window,
    cx: &mut App,
) -> Option<String> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!(
        "af-gpui-mobile-pair-e2e-{}-{nanos}",
        std::process::id()
    ));
    let _root_guard = TempDirGuard(root.clone());
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let home_dir = root.join("home");
    std::fs::create_dir_all(&data_dir).expect("mkdir data");
    std::fs::create_dir_all(&lock_dir).expect("mkdir lock");
    std::fs::create_dir_all(&home_dir).expect("mkdir home");
    let ts_state = root.join("ts-state.txt");
    let ts_stub = write_fake_tailscale_bin(&root, "gpui-e2e.tailnet.ts.net", &ts_state);
    let token = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let (base_url, _server_guard) =
        start_isolated_desk_server(&root, &data_dir, &home_dir, &ts_stub, token);

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio rt");
    let client = DeskClient::new(DeskConfig::new(&base_url, token).expect("DeskConfig"))
        .expect("DeskClient");

    let (net_off, probe_off, fail_closed_err) = rt.block_on(async {
        let net = client
            .get_network_status()
            .await
            .expect("get_network_status initial");
        let probe = client
            .probe_tailscale_vpn()
            .await
            .expect("probe_tailscale_vpn");
        let fail = client
            .issue_mobile_pair(Some(MobileScope::MobileStandard))
            .await
            .expect_err("issue_mobile_pair without tailscale must fail closed");
        (net, probe, fail)
    });
    if net_off.remote || net_off.listening != NetworkListeningMode::Loopback {
        return Some(format!("unexpected initial network status: {net_off:?}"));
    }
    if net_off.addresses.len() != 1 || net_off.addresses[0].kind != NetworkAddressKind::Local {
        return Some(format!(
            "expected 1 local address when off, got {:?}",
            net_off.addresses
        ));
    }
    if !probe_off.https_serve_enabled
        || probe_off.dns_name.as_deref() != Some("gpui-e2e.tailnet.ts.net")
    {
        return Some(format!("unexpected fake-CLI probe: {probe_off:?}"));
    }
    if !fail_closed_err
        .to_string()
        .contains("tailscale_not_enabled")
    {
        return Some(format!(
            "expected tailscale_not_enabled fail-closed error, got {fail_closed_err}"
        ));
    }

    let sim_calls: Arc<Mutex<Vec<(MobileScope, bool, u64)>>> = Arc::new(Mutex::new(Vec::new()));
    let sim_calls_hook = Arc::clone(&sim_calls);
    let sim_measured: Rc<RefCell<Option<MobilePairingMeasuredBounds>>> =
        Rc::new(RefCell::new(None));
    let sim_measured_hook = Rc::clone(&sim_measured);

    let sim_view = cx.new(|cx| {
        let mut v = MobilePairingView::new(cx, noop_callbacks());
        v.now_override_secs = Some(fixed_live_now_secs());
        v.layout_observer = Some(Rc::new(move |snap| {
            *sim_measured_hook.borrow_mut() = Some(snap);
        }));
        v.set_scoped_callbacks(
            Arc::new(|_, _, _| {}),
            Arc::new(move |scope, allow_loopback, req_gen| {
                sim_calls_hook
                    .lock()
                    .expect("lock")
                    .push((scope, allow_loopback, req_gen));
            }),
            Arc::new(|_, _| {}),
        );
        v.apply_network_state(
            net_off.clone(),
            Some(TailscaleStatus {
                feature_enabled: true,
                available: Some(true),
                enabled: false,
                ..TailscaleStatus::default()
            }),
            None,
            Some(probe_off.clone()),
            cx,
        );
        v
    });

    let mut sim_root =
        render_modal_scrim(ThemePalette::for_mode(ThemeMode::Dark), sim_view.clone())
            .into_any_element();
    let sim_available = size(
        AvailableSpace::Definite(px(1024.0)),
        AvailableSpace::Definite(px(700.0)),
    );
    sim_root.prepaint_as_root(point(px(0.0), px(0.0)), sim_available, window, cx);

    let sim_snap = sim_measured
        .borrow()
        .clone()
        .expect("sim_view measured bounds");
    let sim_click = sim_snap
        .sim_link_click
        .expect("mobile-issue-sim-link click handler must be wired when !ts_enabled");
    sim_view.update(cx, |v, cx| sim_click(v, cx));

    let sim_req = sim_calls.lock().expect("sim_calls").last().copied();
    let Some((sim_scope, sim_allow_loopback, sim_gen)) = sim_req else {
        return Some("sim link button click did not trigger simulator pair callback".to_string());
    };
    if !sim_allow_loopback {
        return Some(
            "mobile-issue-sim-link button must emit allow_loopback=true to scoped callback"
                .to_string(),
        );
    }
    let sim_pair_res = rt
        .block_on(async {
            client
                .issue_mobile_pair_with_loopback(Some(sim_scope), sim_allow_loopback)
                .await
        })
        .map_err(|e| e.to_string());
    sim_view.update(cx, |v, cx| {
        v.apply_mobile_pair_with_gen(sim_gen, sim_scope, sim_pair_res, cx);
    });
    if !matches!(
        sim_view.read(cx).active_issuance,
        Some(PairingIssuance::LoopbackOnly(_))
    ) {
        return Some(format!(
            "expected LoopbackOnly issuance from real server allowLoopback=true, got {:?}",
            sim_view.read(cx).active_issuance
        ));
    }

    let (ts_on, net_on) = rt.block_on(async {
        let ts = client
            .enable_tailscale(None)
            .await
            .expect("enable_tailscale");
        let net = client
            .get_network_status()
            .await
            .expect("get_network_status after enable");
        (ts, net)
    });
    if !ts_on.enabled
        || net_on.listening != NetworkListeningMode::Network
        || net_on.addresses.len() != 2
        || net_on.addresses[1].kind != NetworkAddressKind::Vpn
    {
        return Some(format!(
            "expected Network listening + 2 addresses after tailscale enable, got ts={ts_on:?} net={net_on:?}"
        ));
    }
    sim_view.update(cx, |v, cx| {
        v.apply_network_state(net_on, Some(ts_on), None, Some(probe_off), cx);
    });
    if sim_view.read(cx).network.addresses.len() != 2 {
        return Some("MobilePairingView did not retain live VPN address".to_string());
    }

    None
}

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct ChildGuard(Option<Child>);

impl ChildGuard {
    fn shutdown(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn resolve_desk_server_bin() -> PathBuf {
    if let Some(bin) = std::env::var_os("AF_DESK_SERVER_BIN").filter(|v| !v.is_empty()) {
        let path = PathBuf::from(bin);
        assert!(
            path.is_file(),
            "AF_DESK_SERVER_BIN missing: {}",
            path.display()
        );
        return path;
    }
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let server_manifest = manifest_dir.join("../../../../server-rs/Cargo.toml");
    let target_dir = std::env::var_os("CARGO_TARGET_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| manifest_dir.join("../../../../server-rs/target"));
    let candidate = target_dir.join("debug/af-desk-server");
    if candidate.is_file() {
        return candidate;
    }
    let status = Command::new("cargo")
        .args(["build", "--locked", "--manifest-path"])
        .arg(&server_manifest)
        .args(["-p", "af-desk-server", "--bin", "af-desk-server"])
        .env("CARGO_TARGET_DIR", &target_dir)
        .status()
        .expect("build af-desk-server");
    assert!(status.success(), "cargo build af-desk-server failed");
    candidate
}

fn write_fake_tailscale_bin(root: &Path, host: &str, state_file: &Path) -> PathBuf {
    let script_path = root.join("fake-tailscale");
    let status_json = format!(
        r#"{{"BackendState":"Running","Self":{{"DNSName":"{host}.","TailscaleIPs":["100.64.9.10"],"CapMap":{{"https":[]}}}}}}"#
    );
    let script = format!(
        "#!/bin/sh\n\
         if [ \"$1\" = \"status\" ] && [ \"$2\" = \"--json\" ]; then\n\
           printf '%s\\n' '{status_json}'\n\
           exit 0\n\
         fi\n\
         if [ \"$1\" = \"serve\" ] && [ \"$2\" = \"status\" ] && [ \"$3\" = \"--json\" ]; then\n\
           if [ -s \"{state}\" ]; then\n\
             IFS='|' read -r sp tgt < \"{state}\"\n\
             printf '{{\"Web\":{{\"{host}:%s\":{{\"Handlers\":{{\"/\":{{\"Proxy\":\"%s\"}}}}}}}}}}\\n' \"$sp\" \"$tgt\"\n\
           else\n\
             printf '{{}}\\n'\n\
           fi\n\
           exit 0\n\
         fi\n\
         if [ \"$1\" = \"serve\" ] && [ \"$2\" = \"--bg\" ]; then\n\
           sp=\"${{4#--https=}}\"\n\
           printf '%s|%s\\n' \"$sp\" \"$5\" > \"{state}\"\n\
           exit 0\n\
         fi\n\
         if [ \"$1\" = \"serve\" ]; then\n\
           rm -f \"{state}\"\n\
           exit 0\n\
         fi\n\
         exit 1\n",
        status_json = status_json,
        state = state_file.display(),
        host = host,
    );
    std::fs::write(&script_path, script).expect("write fake tailscale");
    let mut perms = std::fs::metadata(&script_path).expect("stat").permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&script_path, perms).expect("chmod");
    script_path
}

fn start_isolated_desk_server(
    root: &Path,
    data_dir: &Path,
    fake_home: &Path,
    ts_stub: &Path,
    token: &str,
) -> (String, ChildGuard) {
    let bin = resolve_desk_server_bin();
    let lock_dir = root.join("lock");
    std::fs::create_dir_all(&lock_dir).expect("create lock_dir");
    let migrations_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../server-rs/crates/af-desk-db/migrations");
    let mut child = Command::new(bin)
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            "0",
            "--lock-home",
            lock_dir.to_str().expect("lock_dir utf8"),
            "--data-dir",
            data_dir.to_str().expect("data_dir utf8"),
            "--migrations-dir",
            migrations_dir.to_str().expect("migrations_dir utf8"),
        ])
        .env("AFDESK_TOKEN", token)
        .env("AFDESK_HOME", root)
        .env("AF_DESK_HOME", root)
        .env("HOME", fake_home)
        .env("AFDESK_TAILSCALE_BIN", ts_stub)
        .env_remove("AGY_HOME")
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn af-desk-server");
    let stdout = child.stdout.take().expect("capture stdout");
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let n = reader.read_line(&mut line).expect("read ready line");
    assert!(n > 0, "af-desk-server exited before ready");
    let ready: serde_json::Value = serde_json::from_str(line.trim()).expect("parse ready JSON");
    assert_eq!(ready["ready"], true, "unexpected ready JSON: {ready}");
    let url = ready["url"].as_str().expect("ready url").to_string();
    (url, ChildGuard(Some(child)))
}

impl Render for ClickProbeRoot {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.dispatched {
            self.dispatched = true;
            let remaining = Rc::clone(&self.remaining_windows);
            let all_failures = Rc::clone(&self.all_failures);
            let this_entity = cx.entity().clone();
            window.defer(cx, move |_window, cx| {
                let res = this_entity.update(cx, |root, cx| root.verify_clicked_toggle(cx));
                if let Err(err) = res {
                    all_failures.borrow_mut().push(err);
                }
                finish_if_all_done(&remaining, &all_failures);
            });
        }
        let palette = ThemePalette::for_mode(ThemeMode::Dark);
        render_modal_scrim(palette, self.view.clone())
    }
}

pub fn run() {
    Application::new().run(|cx: &mut App| {
        let remaining_windows = Rc::new(RefCell::new(VIEWPORTS.len() + 2));
        let all_failures = Rc::new(RefCell::new(Vec::new()));
        for (viewport_w, viewport_h) in VIEWPORTS {
            let win_bounds = Bounds::new(
                point(px(0.0), px(0.0)),
                size(px(viewport_w), px(viewport_h)),
            );
            let remaining = Rc::clone(&remaining_windows);
            let failures = Rc::clone(&all_failures);
            if let Err(err) = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(win_bounds)),
                    show: false,
                    focus: false,
                    ..Default::default()
                },
                move |_, cx| {
                    cx.new(|_| ProbeRoot {
                        viewport_w,
                        viewport_h,
                        remaining_windows: remaining,
                        all_failures: failures,
                    })
                },
            ) {
                eprintln!(
                    "FAIL: failed to open hidden layout window {viewport_w}x{viewport_h}: {err}"
                );
                std::process::exit(1);
            }
        }

        let click_bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(1024.0), px(700.0)));
        let remaining = Rc::clone(&remaining_windows);
        let failures = Rc::clone(&all_failures);
        if let Err(err) = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(click_bounds)),
                show: false,
                focus: false,
                ..Default::default()
            },
            move |_, cx| {
                let toggle_calls: Arc<Mutex<Vec<(bool, MobileScope, u64)>>> =
                    Arc::new(Mutex::new(Vec::new()));
                let measured: Rc<RefCell<Option<MobilePairingMeasuredBounds>>> =
                    Rc::new(RefCell::new(None));
                let calls_slot = Arc::clone(&toggle_calls);
                let measured_slot = Rc::clone(&measured);
                let view = cx.new(|cx| {
                    let mut v = MobilePairingView::new(cx, noop_callbacks());
                    v.now_override_secs = Some(fixed_live_now_secs());
                    v.layout_observer = Some(Rc::new(move |snap| {
                        *measured_slot.borrow_mut() = Some(snap);
                    }));
                    v.set_scoped_callbacks(
                        Arc::new(move |enabled, scope, req_gen| {
                            calls_slot
                                .lock()
                                .expect("lock")
                                .push((enabled, scope, req_gen));
                        }),
                        Arc::new(|_, _, _| {}),
                        Arc::new(|_, _| {}),
                    );
                    let prep_gen = v.begin_tailscale_toggle(false, cx);
                    v.apply_tailscale_status_with_gen(
                        prep_gen,
                        false,
                        Ok(TailscaleStatus {
                            feature_enabled: true,
                            available: Some(true),
                            enabled: false,
                            state: TailscaleServeState::Disabled,
                            ..TailscaleStatus::default()
                        }),
                        cx,
                    );
                    v
                });
                cx.new(|_| ClickProbeRoot {
                    view,
                    toggle_calls,
                    measured,
                    dispatched: false,
                    remaining_windows: remaining,
                    all_failures: failures,
                })
            },
        ) {
            eprintln!("FAIL: failed to open hidden click probe window: {err}");
            std::process::exit(1);
        }

        let sim_bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(1024.0), px(700.0)));
        let remaining_sim = Rc::clone(&remaining_windows);
        let failures_sim = Rc::clone(&all_failures);
        if let Err(err) = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(sim_bounds)),
                show: false,
                focus: false,
                ..Default::default()
            },
            move |_, cx| {
                cx.new(|_| SimJourneyRoot {
                    remaining_windows: remaining_sim,
                    all_failures: failures_sim,
                })
            },
        ) {
            eprintln!("FAIL: failed to open hidden sim journey window: {err}");
            std::process::exit(1);
        }
    });
}
