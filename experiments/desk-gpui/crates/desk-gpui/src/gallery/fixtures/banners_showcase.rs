use desk_protocol::{AbortTarget, HostMode};
use gpui::{Div, ParentElement, ScrollHandle, Styled, div, px};

use super::{centered_scroll, gallery_entries, sv};
use crate::banners::{
    CHECK_ADOPT_HOST_COMMAND, FINISH_ADOPT_COMMAND, HOLD_EVERYTHING_COMMAND,
    REMOTE_LOCAL_ONLY_BADGE, render_abort_request_banner, render_connection_status_line,
    render_host_mode_banner, render_remote_attach_card, render_remote_local_only_badge,
    render_vm_runtime_notice,
};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::remote_attach::{RemoteAttachProgress, RemoteAttachStepState};
use crate::surface_state::{ConnectionHealth, HostModeState, PinnedAbortEntry, RequestBanner};
use crate::theme::{ThemePalette, space};

const SOURCES: &[&str] = &["banners.rs"];

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(BannersShowcase, SOURCES;
    "typical", Typical, typical, || sv(&["다시 연결", "컴퓨터를 다시 켠 뒤 멈춰 있어요", "다시 시작", "멈춘 채로 두기", "접수됨", REMOTE_LOCAL_ONLY_BADGE]), None;
    "blocked", Blocked, blocked, || sv(&["읽기만 할 수 있어요", CHECK_ADOPT_HOST_COMMAND, "같은 대상으로 다시 누르기", "다시 시도"]), None;
    "busy", Busy, busy, || sv(&["옮겨 온 데이터를 확인하고 있어요", HOLD_EVERYTHING_COMMAND, FINISH_ADOPT_COMMAND, "요청 중", "취소 중 · 저장 확인 대기"]), None;
    "folded", Blocked, folded, || sv(&["새 작업, 봇, 예약은 시작하지 않아요.", "다시 시작", "펼치기", "다시 시작을 요청했어요"]), Some(8);
    "long-text", LongText, long_text, || sv(&["접수 여부 미확인", "다시 연결", "홈 화면 실행과 저장소는 원격 VM(vm-very-long-destination-host-01.tailnet.ts.net)에서 돕니다. Mac 로컬 전용 기능은 비활성입니다."]), None;
);

fn typical(fx: &mut FixtureCx) -> GalleryView {
    let c = conn("14:22:08", "SSH 포워드 응답 지연");
    let h = HostModeState {
        mode: HostMode::BootHold,
        can_resume: true,
        ..Default::default()
    };
    let a = abort(
        "card-abort-ok",
        run("run-101"),
        RequestBanner::Accepted {
            target: run("run-101"),
        },
    );
    stack_view(fx, "gallery-banners-typical", move |p| {
        vec![
            render_connection_status_line(&c, None, false, p, || {}),
            render_host_mode_banner(&h, true, p, |_| {}, |_, _| {}),
            render_abort_request_banner(&a, true, p, |_, _| {}).map(inset_card),
            Some(render_vm_runtime_notice(
                "봇 화면",
                "vm-prod-01",
                HostMode::Normal,
                p,
            )),
            Some(inset_card(
                div().flex().child(render_remote_local_only_badge(p)),
            )),
        ]
    })
}

fn blocked(fx: &mut FixtureCx) -> GalleryView {
    let h = HostModeState {
        mode: HostMode::Quarantine,
        reason: Some("볼륨 마운트 검증에 실패했습니다.".into()),
        ..Default::default()
    };
    let a = abort(
        "card-abort-rejected",
        req("req-403"),
        RequestBanner::Rejected {
            target: req("req-403"),
            exit_code: 42,
        },
    );
    let prog = RemoteAttachProgress::forward_failed(
        "vm-prod-01",
        Some(14327),
        "포트 4327 포워드 연결이 거부되었습니다.",
    );
    stack_view(fx, "gallery-banners-blocked", move |p| {
        vec![
            render_host_mode_banner(&h, false, p, |_| {}, |_, _| {}),
            render_abort_request_banner(&a, true, p, |_, _| {}).map(inset_card),
            Some(render_vm_runtime_notice(
                "PM 화면",
                "vm-prod-01",
                HostMode::Quarantine,
                p,
            )),
            Some(inset_card(render_remote_attach_card(&prog, p, || {}))),
        ]
    })
}

fn busy(fx: &mut FixtureCx) -> GalleryView {
    let h = HostModeState {
        mode: HostMode::Adopting,
        ..Default::default()
    };
    let r = abort(
        "card-abort-req",
        run("run-202"),
        RequestBanner::Requesting {
            target: run("run-202"),
            started_at_ms: 1_000,
            deadline_ms: 13_000,
        },
    );
    let d = abort(
        "card-abort-pending",
        run("run-203"),
        RequestBanner::AbortingPendingDurability {
            target: run("run-203"),
        },
    );
    let mut prog = RemoteAttachProgress::connecting("vm-staging-02");
    prog.step_issue_code = RemoteAttachStepState::Done;
    prog.step_forward = RemoteAttachStepState::Active;
    prog.local_port = Some(24327);
    stack_view(fx, "gallery-banners-busy", move |p| {
        vec![
            render_host_mode_banner(&h, true, p, |_| {}, |_, _| {}),
            render_abort_request_banner(&r, true, p, |_, _| {}).map(inset_card),
            render_abort_request_banner(&d, true, p, |_, _| {}).map(inset_card),
            Some(inset_card(render_remote_attach_card(&prog, p, || {}))),
        ]
    })
}

fn folded(fx: &mut FixtureCx) -> GalleryView {
    let kept = HostModeState {
        mode: HostMode::BootHold,
        can_resume: true,
        folded: true,
        ..Default::default()
    };
    let requested = HostModeState {
        resume_in_flight: true,
        ..kept.clone()
    };
    stack_view(fx, "gallery-banners-folded", move |p| {
        vec![
            render_host_mode_banner(&kept, true, p, |_| {}, |_, _| {}),
            render_host_mode_banner(&requested, true, p, |_| {}, |_, _| {}),
        ]
    })
}

fn long_text(fx: &mut FixtureCx) -> GalleryView {
    let c = conn(
        "09:15:42",
        "매우긴원격터널종료사유-네트워크인터페이스변경및재협상시간초과-확인필요",
    );
    let h = HostModeState {
        mode: HostMode::BootHold,
        can_resume: true,
        resume_error: Some(
            "다시 시작하는 명령이 실패했어요. 서버가 있는 컴퓨터를 확인하고 다시 눌러 주세요."
                .into(),
        ),
        ..Default::default()
    };
    let a = abort(
        "card-abort-unknown",
        req("req-unknown-01"),
        RequestBanner::Unknown {
            target: req("req-unknown-01"),
            board_shows_no_marker: true,
        },
    );
    stack_view(fx, "gallery-banners-long", move |p| {
        vec![
            render_connection_status_line(&c, None, false, p, || {}),
            render_host_mode_banner(&h, true, p, |_| {}, |_, _| {}),
            render_abort_request_banner(&a, true, p, |_, _| {}).map(inset_card),
            Some(render_vm_runtime_notice(
                "홈 화면",
                "vm-very-long-destination-host-01.tailnet.ts.net",
                HostMode::Normal,
                p,
            )),
        ]
    })
}

fn inset_card(el: Div) -> Div {
    div()
        .w_full()
        .px(px(space::S4U))
        .flex()
        .flex_col()
        .child(el)
}

fn stack_view(
    fx: &mut FixtureCx,
    id: &'static str,
    build: impl Fn(&'static ThemePalette) -> Vec<Option<Div>> + 'static,
) -> GalleryView {
    let (theme, palette, scroll) = (
        fx.theme,
        ThemePalette::for_mode(fx.theme),
        ScrollHandle::new(),
    );
    Box::new(move || {
        centered_scroll(
            id,
            &scroll,
            theme,
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(space::S3U))
                .children(build(palette).into_iter().flatten()),
        )
    })
}

fn run(r: &str) -> AbortTarget {
    AbortTarget::Run {
        project: "proj-demo".into(),
        run: r.into(),
    }
}

fn req(id: &str) -> AbortTarget {
    AbortTarget::Request {
        project: "proj-demo".into(),
        request_id: id.into(),
    }
}

fn abort(key: &str, pinned_target: AbortTarget, banner: RequestBanner) -> PinnedAbortEntry {
    PinnedAbortEntry {
        card_key: key.into(),
        pinned_target,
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
