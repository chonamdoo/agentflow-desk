use std::sync::Arc;

use desk_protocol::{
    MobilePairResponse, MobileScope, NetworkAddress, NetworkAddressKind, NetworkListeningMode,
    NetworkStatus, RemoteDevice, TailscaleServeState, TailscaleStatus,
};
use gpui::{AppContext, IntoElement};

use super::{gallery_entries, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::mobile_pairing_view::{MobilePairingCallbacks, MobilePairingView};

const SOURCES: &[&str] = &["mobile_pairing_view.rs"];

const LONG_DEVICE_LABEL: &str = "원격검토전용-모바일테스트단말-01";
const LONG_STATUS_BANNER: &str =
    "https://very-long-tailscale-host-name.tailnet-01.ts.net:4327 연결 준비됨";

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(MobilePairingView, SOURCES;
    "typical", Typical, typical, || sv(&["모바일 기기 연결", "기기 1대", "내 iPhone", "429103"]), None;
    "empty", Empty, empty, || sv(&["모바일 기기 연결", "기기 0대", "연결된 모바일 또는 원격 기기가 없습니다."]), None;
    "busy", Busy, busy, || sv(&["모바일 기기 연결", "불러오는 중…", "연결 중…"]), None;
    "error", Blocked, error, || sv(&["모바일 기기 연결", "모바일 페어링 QR 발급에 실패했습니다."]), None;
    "long-text", LongText, long_text, || sv(&["모바일 기기 연결", LONG_DEVICE_LABEL, LONG_STATUS_BANNER]), None;
);

fn typical(fx: &mut FixtureCx) -> GalleryView {
    let network = NetworkStatus {
        enabled: true,
        password_set: true,
        listening: NetworkListeningMode::Network,
        port: 4327,
        addresses: vec![NetworkAddress {
            kind: NetworkAddressKind::Lan,
            label: "LAN".into(),
            interface_name: Some("en0".into()),
            host: "192.168.1.42".into(),
            url: "http://192.168.1.42:4327".into(),
        }],
        devices: vec![device("dev-1", "내 iPhone", "ios")],
        ..Default::default()
    };
    let pair = MobilePairResponse {
        recommended_base_url: "https://desk.tailnet.ts.net".into(),
        pair_uri:
            "agentflow://pair?host=https%3A%2F%2Fdesk.tailnet.ts.net&code=PAIR1234&scope=operator"
                .into(),
        code: "PAIR1234".into(),
        expires_at: "2026-12-07T02:00:00Z".into(),
        environment_id: "env-1".into(),
        loopback_only: Some(false),
        tailscale_https_enabled: Some(true),
        verification_code: Some("429103".into()),
        ..Default::default()
    };
    modal_view(fx, move |v, cx| {
        v.apply_network_state(network, Some(tailscale(true)), None, None, cx);
        v.apply_mobile_pair(Ok(pair), cx);
    })
}

fn empty(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, |v, cx| {
        v.apply_network_state(
            NetworkStatus::default(),
            Some(tailscale(false)),
            None,
            None,
            cx,
        );
    })
}

fn busy(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, |v, cx| {
        v.apply_network_state(
            NetworkStatus::default(),
            Some(tailscale(false)),
            None,
            None,
            cx,
        );
        v.loading = true;
        v.pair_busy = true;
    })
}

fn error(fx: &mut FixtureCx) -> GalleryView {
    modal_view(fx, |v, cx| {
        v.apply_network_state(
            NetworkStatus::default(),
            Some(tailscale(false)),
            None,
            None,
            cx,
        );
        v.error_message = Some("모바일 페어링 QR 발급에 실패했습니다.".into());
    })
}

fn long_text(fx: &mut FixtureCx) -> GalleryView {
    let network = NetworkStatus {
        enabled: true,
        password_set: true,
        listening: NetworkListeningMode::Network,
        port: 4327,
        devices: vec![device("dev-long", LONG_DEVICE_LABEL, "ios")],
        ..Default::default()
    };
    modal_view(fx, move |v, cx| {
        v.apply_network_state(network, Some(tailscale(true)), None, None, cx);
        v.status_banner = Some(LONG_STATUS_BANNER.into());
    })
}

fn modal_view(
    fx: &mut FixtureCx,
    configure: impl FnOnce(&mut MobilePairingView, &mut gpui::Context<MobilePairingView>) + 'static,
) -> GalleryView {
    let theme = fx.theme;
    let view = fx.app.new(|cx| {
        let mut view = MobilePairingView::new(
            cx,
            MobilePairingCallbacks {
                on_refresh: Arc::new(|| {}),
                on_issue_mobile_pair: Arc::new(|_| {}),
                on_toggle_tailscale: Arc::new(|_| {}),
                on_issue_tailscale_pair: Arc::new(|_| {}),
                on_revoke_device: Arc::new(|_| {}),
                on_revoke_all_devices: Arc::new(|| {}),
                on_close: Arc::new(|| {}),
            },
        );
        view.theme_mode = theme;
        view.now_override_secs = Some(1_796_000_000);
        configure(&mut view, cx);
        view
    });
    Box::new(move || view.clone().into_any_element())
}

fn tailscale(enabled: bool) -> TailscaleStatus {
    TailscaleStatus {
        feature_enabled: true,
        available: Some(true),
        ok: Some(true),
        state: if enabled {
            TailscaleServeState::ServeReady
        } else {
            TailscaleServeState::Disabled
        },
        enabled,
        host: enabled.then(|| "desk.tailnet.ts.net".into()),
        dns_name: enabled.then(|| "desk.tailnet.ts.net".into()),
        base_url: enabled.then(|| "https://desk.tailnet.ts.net".into()),
        ..Default::default()
    }
}

fn device(id: &str, label: &str, platform: &str) -> RemoteDevice {
    RemoteDevice {
        id: id.into(),
        label: label.into(),
        platform: Some(platform.into()),
        scope: Some(MobileScope::MobileStandard.as_str().into()),
        bound_host: Some("desk.tailnet.ts.net".into()),
        address: Some("100.64.0.12".into()),
        created_at: "2026-12-06T00:00:00Z".into(),
        last_seen_at: "2026-12-06T23:55:00Z".into(),
        expires_at: "2026-12-20T00:00:00Z".into(),
        current: true,
        ..Default::default()
    }
}
