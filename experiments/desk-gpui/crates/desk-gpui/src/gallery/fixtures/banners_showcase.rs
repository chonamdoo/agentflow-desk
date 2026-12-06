use desk_protocol::{AbortTarget, HostMode};
use gpui::{Div, ParentElement, ScrollHandle, Styled, div, px};

use super::{centered_scroll, gallery_entries, sv};
use crate::banners::{
    REMOTE_LOCAL_ONLY_BADGE, render_abort_request_banner, render_disconnect_banner,
    render_host_mode_banner, render_remote_attach_card, render_remote_local_only_badge,
    render_vm_runtime_notice,
};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::remote_attach::{RemoteAttachProgress, RemoteAttachStepState};
use crate::surface_state::{ConnectionHealth, HostModeState, PinnedAbortEntry, RequestBanner};
use crate::theme::{ThemePalette, space};

const SOURCES: &[&str] = &["banners.rs"];

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(BannersShowcase, SOURCES;
    "typical", Typical, typical, || sv(&["다시 붙기", "▶ 재개", "접수됨", REMOTE_LOCAL_ONLY_BADGE]), None;
    "blocked", Blocked, blocked, || sv(&["같은 대상으로 다시 누르기", "다시 시도"]), None;
    "busy", Busy, busy, || sv(&["받는 중", "요청 중", "취소 중 · 저장 확인 대기"]), None;
    "long-text", LongText, long_text, || sv(&["접수 여부 미확인", "다시 붙기"]), None;
);

fn typical(fx: &mut FixtureCx) -> GalleryView {
    let c = conn("14:22:08", "SSH 포워드 응답 지연");
    let h = host(HostMode::BootHold, true, false, None, None);
    let a = abort(
        "card-abort-ok",
        "run-101",
        RequestBanner::Accepted {
            target: run_target("run-101"),
        },
    );
    stack_view(fx, "gallery-banners-typical", move |p| {
        vec![
            render_disconnect_banner(&c, p, || {}),
            render_host_mode_banner(&h, true, p, || {}),
            render_abort_request_banner(&a, true, p, |_, _| {}),
            Some(render_vm_runtime_notice(
                "봇 화면",
                "vm-prod-01",
                HostMode::Normal,
                p,
            )),
            Some(div().flex().child(render_remote_local_only_badge(p))),
        ]
    })
}

fn blocked(fx: &mut FixtureCx) -> GalleryView {
    let h = host(
        HostMode::Quarantine,
        false,
        false,
        None,
        Some("볼륨 마운트 검증에 실패했습니다."),
    );
    let target = req_target("req-403");
    let a = PinnedAbortEntry {
        card_key: "card-abort-rejected".into(),
        pinned_target: target.clone(),
        banner: RequestBanner::Rejected {
            target,
            exit_code: 42,
        },
        want_cancel: false,
    };
    let prog = RemoteAttachProgress::forward_failed(
        "vm-prod-01",
        Some(14327),
        "포트 4327 포워드 연결이 거부되었습니다.",
    );
    stack_view(fx, "gallery-banners-blocked", move |p| {
        vec![
            render_host_mode_banner(&h, false, p, || {}),
            render_abort_request_banner(&a, true, p, |_, _| {}),
            Some(render_vm_runtime_notice(
                "PM 화면",
                "vm-prod-01",
                HostMode::Quarantine,
                p,
            )),
            Some(render_remote_attach_card(&prog, p, || {})),
        ]
    })
}

fn busy(fx: &mut FixtureCx) -> GalleryView {
    let h = host(HostMode::Adopting, false, true, None, None);
    let r = abort(
        "card-abort-req",
        "run-202",
        RequestBanner::Requesting {
            target: run_target("run-202"),
            started_at_ms: 1_000,
            deadline_ms: 13_000,
        },
    );
    let d = abort(
        "card-abort-pending",
        "run-203",
        RequestBanner::AbortingPendingDurability {
            target: run_target("run-203"),
        },
    );
    let mut prog = RemoteAttachProgress::connecting("vm-staging-02");
    prog.step_issue_code = RemoteAttachStepState::Done;
    prog.step_forward = RemoteAttachStepState::Active;
    prog.local_port = Some(24327);
    stack_view(fx, "gallery-banners-busy", move |p| {
        vec![
            render_host_mode_banner(&h, true, p, || {}),
            render_abort_request_banner(&r, true, p, |_, _| {}),
            render_abort_request_banner(&d, true, p, |_, _| {}),
            Some(render_remote_attach_card(&prog, p, || {})),
        ]
    })
}

fn long_text(fx: &mut FixtureCx) -> GalleryView {
    let c = conn(
        "09:15:42",
        "매우긴원격터널종료사유-네트워크인터페이스변경및재협상시간초과-확인필요",
    );
    let h = host(
        HostMode::BootHold,
        true,
        false,
        Some("재개 요청 응답 시간 초과: 원격 호스트 상태를 확인하세요."),
        None,
    );
    let target = req_target("req-unknown-01");
    let a = PinnedAbortEntry {
        card_key: "card-abort-unknown".into(),
        pinned_target: target.clone(),
        banner: RequestBanner::Unknown {
            target,
            board_shows_no_marker: true,
        },
        want_cancel: true,
    };
    stack_view(fx, "gallery-banners-long", move |p| {
        vec![
            render_disconnect_banner(&c, p, || {}),
            render_host_mode_banner(&h, true, p, || {}),
            render_abort_request_banner(&a, true, p, |_, _| {}),
            Some(render_vm_runtime_notice(
                "홈 화면",
                "vm-very-long-destination-host-01.tailnet.ts.net",
                HostMode::BootHold,
                p,
            )),
        ]
    })
}

fn stack_view(
    fx: &mut FixtureCx,
    id: &'static str,
    build: impl Fn(&'static ThemePalette) -> Vec<Option<Div>> + 'static,
) -> GalleryView {
    let theme = fx.theme;
    let palette = ThemePalette::for_mode(theme);
    let scroll = ScrollHandle::new();
    Box::new(move || {
        let stack = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .children(build(palette).into_iter().flatten());
        centered_scroll(id, &scroll, theme, stack)
    })
}

fn run_target(run: &str) -> AbortTarget {
    AbortTarget::Run {
        project: "proj-demo".into(),
        run: run.into(),
    }
}

fn req_target(id: &str) -> AbortTarget {
    AbortTarget::Request {
        project: "proj-demo".into(),
        request_id: id.into(),
    }
}

fn abort(key: &str, run: &str, banner: RequestBanner) -> PinnedAbortEntry {
    PinnedAbortEntry {
        card_key: key.into(),
        pinned_target: run_target(run),
        banner,
        want_cancel: true,
    }
}

fn conn(hms: &str, reason: &str) -> ConnectionHealth {
    ConnectionHealth {
        connected: false,
        last_connected_at_hms: hms.into(),
        disconnect_reason: Some(reason.into()),
        ..Default::default()
    }
}

fn host(
    mode: HostMode,
    can_resume: bool,
    resume_in_flight: bool,
    resume_error: Option<&str>,
    reason: Option<&str>,
) -> HostModeState {
    HostModeState {
        mode,
        headless_host: true,
        can_resume,
        resume_in_flight,
        resume_error: resume_error.map(str::to_string),
        reason: reason.map(str::to_string),
    }
}
