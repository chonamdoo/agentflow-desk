use std::sync::Arc;

use desk_protocol::qa_browser::{
    QaBrowserConsoleEntry, QaBrowserDiagnostics, QaBrowserNetworkError, QaBrowserSessionSummary,
    QaMobileDevice,
};
use desk_protocol::{CAPABILITIES_SCHEMA, Capabilities, CapabilityId, CapabilityState, QaPlatform};
use gpui::{AppContext, IntoElement, ParentElement, Styled, div};

use super::{gallery_entries, sv};
use crate::features::qa::browser_panel::{DiagnosticsTab, QaBrowserPanel};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};

const SOURCES: &[&str] = &["features/qa/browser_panel.rs"];
const LONG_LOG: &str = "TypeError: cannot read properties of undefined (reading 'summary') at http://127.0.0.1:4173/assets/index-release-bundle.js:1842:19";

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(QaBrowserPanel, SOURCES;
    "typical", Typical, typical, || sv(&["화면 크기", "콘솔", "네트워크", "QA 검사"]), None;
    "empty", Empty, empty, || sv(&["브라우저 시작", "감지된 기기가 없어요."]), None;
    "dense", Dense, dense, || sv(&["가상 기기 · 1개 실행 중 (안 쓰면 끄기로 메모리 절약)", "열려 있는 브라우저", "QA 대시보드"]), None;
    "blocked", Blocked, blocked, || sv(&["요청을 처리하지 못했어요.", "문제 해결 정보"]), None;
    "ios-touch-blocked", Blocked, ios_touch_blocked, || sv(&["화면 보기 전용", "터치 · 텍스트 입력 비활성화", "iOS 시뮬레이터는 현재 부팅, 앱 실행, 화면 캡처만 지원합니다. 터치와 텍스트 자동 입력은 지원되지 않습니다."]), None;
    "long-text", LongText, long_text, || sv(&["콘솔", &format!("[error] {LONG_LOG}")]), None;
);

fn sample_session(url: &str, title: &str, errors: usize) -> QaBrowserSessionSummary {
    QaBrowserSessionSummary {
        session_id: "qa-sess-1".into(),
        url: url.into(),
        title: title.into(),
        preset: "desktop".into(),
        width: 1280,
        height: 800,
        is_mobile: false,
        console_error_count: errors,
        network_error_count: 1,
        frame_seq: 4,
    }
}

fn build_panel(
    fx: &mut FixtureCx,
    configure: impl FnOnce(&mut QaBrowserPanel, &mut gpui::Context<QaBrowserPanel>) + 'static,
) -> GalleryView {
    let theme = fx.theme;
    let panel = fx.app.new(|cx| {
        let mut panel = QaBrowserPanel::new(Arc::new(|_, _| {}), cx);
        let caps = Capabilities {
            schema: CAPABILITIES_SCHEMA,
            items: CapabilityId::ALL
                .iter()
                .map(|id| (id.id().to_string(), CapabilityState::Available))
                .collect(),
            ..Default::default()
        };
        panel.set_capabilities(Some(caps), cx);
        panel.set_context(false, theme, Some("proj-qa"), cx);
        configure(&mut panel, cx);
        panel
    });
    Box::new(move || {
        div()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(panel.clone())
            .into_any_element()
    })
}

fn typical(fx: &mut FixtureCx) -> GalleryView {
    build_panel(fx, |p, _| {
        let session = sample_session("http://127.0.0.1:4173/runs", "QA 대시보드", 1);
        p.diagnostics = Some(QaBrowserDiagnostics {
            session: session.clone(),
            console: vec![QaBrowserConsoleEntry {
                level: "info".into(),
                text: "render ready".into(),
                ts_ms: 100,
            }],
            network_errors: Vec::new(),
        });
        p.diagnostics_tab = Some(DiagnosticsTab::Console);
        p.session = Some(session);
        p.devices = vec![QaMobileDevice {
            platform: QaPlatform::Ios,
            device_id: "sim-1".into(),
            name: "iPhone 16".into(),
            state: "Booted".into(),
            can_touch: false,
            touch_blocked_reason: Some(
                "iOS 시뮬레이터는 현재 부팅, 앱 실행, 화면 캡처만 지원합니다. 터치와 텍스트 자동 입력은 지원되지 않습니다."
                    .into(),
            ),
        }];
    })
}

fn empty(fx: &mut FixtureCx) -> GalleryView {
    build_panel(fx, |_, _| {})
}

fn dense(fx: &mut FixtureCx) -> GalleryView {
    build_panel(fx, |p, _| {
        p.sessions = vec![
            sample_session("http://127.0.0.1:4173/runs", "QA 대시보드", 0),
            QaBrowserSessionSummary {
                session_id: "qa-sess-2".into(),
                title: "모바일 뷰".into(),
                ..sample_session("http://127.0.0.1:4173/mobile", "모바일 뷰", 0)
            },
        ];
        p.devices = vec![
            QaMobileDevice {
                platform: QaPlatform::Android,
                device_id: "emu-5554".into(),
                name: "Pixel 8".into(),
                state: "device".into(),
                can_touch: true,
                touch_blocked_reason: None,
            },
            QaMobileDevice {
                platform: QaPlatform::Ios,
                device_id: "sim-2".into(),
                name: "iPhone 15".into(),
                state: "Shutdown".into(),
                can_touch: false,
                touch_blocked_reason: Some(
                    "iOS 시뮬레이터는 현재 부팅, 앱 실행, 화면 캡처만 지원합니다. 터치와 텍스트 자동 입력은 지원되지 않습니다."
                        .into(),
                ),
            },
        ];
    })
}

fn blocked(fx: &mut FixtureCx) -> GalleryView {
    build_panel(fx, |p, cx| {
        p.open_loopback_url("https://blocked.example.com".into(), cx);
    })
}

fn ios_touch_blocked(fx: &mut FixtureCx) -> GalleryView {
    build_panel(fx, |p, cx| {
        p.devices = vec![QaMobileDevice {
            platform: QaPlatform::Ios,
            device_id: "sim-1".into(),
            name: "iPhone 16".into(),
            state: "Booted".into(),
            can_touch: false,
            touch_blocked_reason: Some(
                "iOS 시뮬레이터는 현재 부팅, 앱 실행, 화면 캡처만 지원합니다. 터치와 텍스트 자동 입력은 지원되지 않습니다."
                    .into(),
            ),
        }];
        p.focus_mobile_device(Some("ios".into()), Some("sim-1".into()), cx);
    })
}

fn long_text(fx: &mut FixtureCx) -> GalleryView {
    build_panel(fx, |p, _| {
        let session = sample_session("http://127.0.0.1:4173/runs", "진단 콘솔", 1);
        p.diagnostics = Some(QaBrowserDiagnostics {
            session: session.clone(),
            console: vec![QaBrowserConsoleEntry {
                level: "error".into(),
                text: LONG_LOG.into(),
                ts_ms: 200,
            }],
            network_errors: vec![QaBrowserNetworkError {
                url: "http://127.0.0.1:4173/api/runs".into(),
                error_text: "timeout".into(),
                status: Some(504),
                ts_ms: 210,
            }],
        });
        p.diagnostics_tab = Some(DiagnosticsTab::Console);
        p.session = Some(session);
    })
}
