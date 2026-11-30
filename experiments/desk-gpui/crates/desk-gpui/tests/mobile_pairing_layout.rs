#![forbid(unsafe_code)]
#![allow(dead_code, unused_imports)]

#[path = "../src/bot_avatars.rs"]
mod bot_avatars;
#[path = "../src/composer.rs"]
mod composer;
#[path = "../src/icons.rs"]
mod icons;
#[path = "../src/ime.rs"]
mod ime;
#[path = "../src/mobile_pairing_view.rs"]
mod mobile_pairing_view;
#[path = "../src/theme.rs"]
mod theme;
#[path = "../src/ui_components.rs"]
mod ui_components;

use std::cell::RefCell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::sync::Arc;

use desk_protocol::{
    MobilePairCandidate, MobilePairResponse, MobileScope, NetworkAddress, NetworkAddressKind,
    NetworkListeningMode, NetworkStatus, RemoteDevice, TailscalePairResponse, TailscaleServeState,
    TailscaleStatus, TailscaleVpnProbe,
};
use gpui::{
    App, AppContext, Application, AvailableSpace, Bounds, Context, IntoElement, ParentElement,
    Pixels, Render, Styled, Window, WindowBounds, WindowOptions, canvas, div, point, px, size,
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
    ExpiredTailscaleQr,
}

impl Scenario {
    fn label(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::LocalLoopbackWarning => "local_loopback_warning",
            Self::TailscaleHttpsDisabledWarning => "ts_https_disabled_warning",
            Self::FullTailscaleAndQr => "full_tailscale",
            Self::FullTailscaleGuideExpanded => "full_tailscale_guide_expanded",
            Self::ExpiredTailscaleQr => "expired_tailscale_qr",
        }
    }

    fn shows_scannable_card(self) -> bool {
        matches!(
            self,
            Self::FullTailscaleAndQr | Self::FullTailscaleGuideExpanded | Self::ExpiredTailscaleQr
        )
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
                let ts_gen = view.begin_tailscale_pair_request(cx);
                assert!(ts_gen > toggle_gen);
                view.apply_tailscale_pair_with_gen(
                    ts_gen,
                    Ok(TailscalePairResponse {
                        pair_id: "pair-ts-1".to_string(),
                        code: "afp_test_0123456789abcdef".to_string(),
                        qr_uri: "afdesk-pair://v1?url=https%3A%2F%2Fmacbookpro.tail64535c.ts.net&code=afp_test_0123456789abcdef&env=env-test-1&scope=mobile%3Astandard".to_string(),
                        pair_uri: Some(GOLDEN_TS_PAIR_URI.to_string()),
                        base_url: Some("https://macbookpro.tail64535c.ts.net".to_string()),
                        scope: MobileScope::MobileStandard,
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
                                && active.pair_uri == GOLDEN_TS_PAIR_URI
                                && active.verification_code == "9ED \u{2014} CA4"
                                && !active.is_expired(fixed_live_now_secs())
                    ),
                    "Tailscale QR must replace the earlier local issuance with the golden SAS code"
                );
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
        return Err(format!("{tag}: modal width {modal_w:.1} exceeded max_w 760"));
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

    if scenario.shows_scannable_card() {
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

fn verify_tailscale_enable_auto_issuance_and_scope_caption(cx: &mut App) -> Result<(), String> {
    let view = cx.new(|cx| MobilePairingView::new(cx, noop_callbacks()));
    view.update(cx, |view, cx| {
        view.now_override_secs = Some(fixed_live_now_secs());
        let req_gen = view.begin_tailscale_toggle(true, cx);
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
    let accepted = view.read(cx);
    match &accepted.active_issuance {
        Some(PairingIssuance::Scannable(active)) => {
            if active.source != IssuanceSource::Tailscale
                || active.verification_code != "9ED \u{2014} CA4"
                || active.pair_uri != GOLDEN_TS_PAIR_URI
            {
                return Err("Tailscale enable auto-issuance payload mismatch".to_string());
            }
        }
        other => {
            return Err(format!(
                "Tailscale enable must accept auto-issued QR, got {other:?}"
            ));
        }
    }

    let readonly_uri = GOLDEN_TS_PAIR_URI.replace("mobile%3Astandard", "mobile%3Areadonly");
    view.update(cx, |view, cx| {
        let req_gen = view.begin_tailscale_pair_request(cx);
        view.apply_tailscale_pair_with_gen(
            req_gen,
            Ok(TailscalePairResponse {
                pair_id: "pair-ro".to_string(),
                code: "afp_test_0123456789abcdef".to_string(),
                pair_uri: Some(readonly_uri),
                scope: MobileScope::MobileReadonly,
                host: "macbookpro.tail64535c.ts.net".to_string(),
                expires_at: FIXED_EXPIRES_AT.to_string(),
                ok: Some(true),
                enabled: Some(true),
                ..TailscalePairResponse::default()
            }),
            cx,
        );
    });
    let ro_state = view.read(cx);
    if !matches!(
        &ro_state.active_issuance,
        Some(PairingIssuance::Scannable(active)) if active.scope == MobileScope::MobileReadonly
    ) {
        return Err("readonly pair_uri must decode to MobileReadonly".to_string());
    }
    Ok(())
}

fn run_viewport_checks(
    viewport_w: f32,
    viewport_h: f32,
    window: &mut Window,
    cx: &mut App,
) -> Vec<String> {
    let mut failures = Vec::new();
    if let Err(err) = verify_tailscale_enable_auto_issuance_and_scope_caption(cx) {
        failures.push(err);
    }
    let themes = [ThemeMode::Dark, ThemeMode::Light];
    let scenarios = [
        Scenario::Empty,
        Scenario::LocalLoopbackWarning,
        Scenario::TailscaleHttpsDisabledWarning,
        Scenario::FullTailscaleAndQr,
        Scenario::FullTailscaleGuideExpanded,
        Scenario::ExpiredTailscaleQr,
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
                        all_failures
                            .borrow_mut()
                            .push(format!("panic during layout measurement at {viewport_w}x{viewport_h}"));
                    }
                }
                let mut left = remaining.borrow_mut();
                *left = left.saturating_sub(1);
                if *left == 0 {
                    let failures = all_failures.borrow();
                    if failures.is_empty() {
                        println!("mobile_pairing_layout: all 36 CoreText/Taffy checks passed");
                        std::process::exit(0);
                    } else {
                        for failure in failures.iter() {
                            eprintln!("FAIL: {failure}");
                        }
                        std::process::exit(1);
                    }
                }
            },
            |_, _, _, _| {},
        )
        .size_full()
    }
}

fn main() {
    Application::new().run(|cx: &mut App| {
        let remaining_windows = Rc::new(RefCell::new(VIEWPORTS.len()));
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
                eprintln!("FAIL: failed to open hidden layout window {viewport_w}x{viewport_h}: {err}");
                std::process::exit(1);
            }
        }
    });
}
