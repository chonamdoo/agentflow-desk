use gpui::{IntoElement, ParentElement, ScrollHandle, Styled, div, px, rgb};

use super::{card_panel, centered_scroll, gallery_entries, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::theme::{ThemePalette, nara_layout, space};
use crate::ui_components::nara::{
    ConversationFilter, FilterCapsuleCounts, HostPressureKind, HostResourcesSnapshot, NaraAskCard,
    NaraCalItem, NaraConnectionLineState, NaraDisplayLang, NaraDockPanel, NaraFlowStep,
    NaraFormRow, NaraHead, NaraHistRow, NaraInputBar, NaraMessage, NaraNote, NaraNumCard,
    NaraOutputTile, NaraPartId, NaraPickMenu, NaraPipSpec, NaraRow, NaraRunLine, NaraSentRow,
    NaraSheet, NaraShellFrame, NaraSiftCard, NaraStopControl, NaraViewFrame, PartState, RowState,
    RunningServerItem, ServerSourceKind, host_resource_notice_copy, nara_ask, nara_cal,
    nara_connection_line_for_lang, nara_dock, nara_filter_capsule_grid, nara_flow, nara_form,
    nara_head, nara_hist, nara_host_notice_bar, nara_host_notice_box, nara_input, nara_msg,
    nara_note, nara_num, nara_out, nara_pick, nara_row, nara_rstack_with_pip, nara_run,
    nara_running_servers_section, nara_sent, nara_sheet, nara_shell, nara_sift, nara_stop,
    nara_thread_dock, nara_toggle_switch, nara_view,
};

const PARTS_SOURCES: &[&str] = &[
    "desk-ui-kit/src/nara/mod.rs",
    "desk-ui-kit/src/nara/closed_slots.rs",
    "desk-ui-kit/src/nara/shell_parts.rs",
    "desk-ui-kit/src/nara/chat_parts.rs",
    "desk-ui-kit/src/nara/work_parts.rs",
];
const LONG_LABEL: &str =
    "긴제목-프로젝트빌드결과와실행중인서버주소를한눈에확인하고안전하게정리합니다";

pub const PARTS_ENTRIES: &[GalleryEntry] = gallery_entries!(NaraParts, PARTS_SOURCES;
    "typical", Typical, parts_typical, || sv(&["Nara 공통 부품 21개", "앱 틀", "멈추기"]), None;
    "empty", Empty, parts_empty, || sv(&["볼 것이 없어요.", "찾는 것이 없어요."]), None;
    "dense", Dense, parts_dense, || sv(&["Nara 공통 부품 21개", "지금 보내기", "12 KB · 실행 주의"]), None;
    "long-text", LongText, parts_long_text, || sv(&[LONG_LABEL]), None;
    "blocked", Blocked, parts_blocked, || sv(&["저장 공간이 부족해요", "연결 끊김"]), None;
    "busy", Busy, parts_busy, || sv(&["멈추기", "Nara · 테스트 실행 중"]), None;
);

pub const SHELL_ENTRIES: &[GalleryEntry] = gallery_entries!(NaraShell, PARTS_SOURCES;
    "typical", Typical, shell_typical, || sv(&["Nara", "전체", "진행 중", "답 기다림", "안 읽음"]), None;
    "empty", Empty, shell_empty, || sv(&["Nara", "첫 일을 맡겨 보세요"]), None;
    "dense", Dense, shell_dense, || sv(&["실행 중인 서버", "Pixel 10", "더 보기"]), None;
    "long-text", LongText, shell_long_text, || sv(&[LONG_LABEL]), None;
    "blocked", Blocked, shell_blocked, || sv(&["서버와 연결이 끊어졌습니다"]), None;
    "busy", Busy, shell_busy, || sv(&["작업실이 바빠요"]), None;
);

fn sample_servers() -> Vec<RunningServerItem> {
    vec![
        RunningServerItem {
            host: "127.0.0.1".into(),
            port: 3000,
            url: "http://127.0.0.1:3000".into(),
            label: "웹 앱".into(),
            source: ServerSourceKind::Project,
            project_id: Some("p1".into()),
        },
        RunningServerItem {
            host: "127.0.0.1".into(),
            port: 5173,
            url: "http://127.0.0.1:5173".into(),
            label: "미리보기".into(),
            source: ServerSourceKind::Agent,
            project_id: None,
        },
        RunningServerItem {
            host: "127.0.0.1".into(),
            port: 8080,
            url: "http://127.0.0.1:8080".into(),
            label: "API".into(),
            source: ServerSourceKind::Project,
            project_id: Some("p2".into()),
        },
        RunningServerItem {
            host: "127.0.0.1".into(),
            port: 9000,
            url: "http://127.0.0.1:9000".into(),
            label: "모니터".into(),
            source: ServerSourceKind::Host,
            project_id: None,
        },
    ]
}

fn sample_host_notice(
    kind: HostPressureKind,
    connected: bool,
) -> Option<crate::ui_components::nara::HostResourceNotice> {
    let snap = HostResourcesSnapshot {
        host_name: Some("작업실".into()),
        cpu_busy_ratio: Some(0.94),
        overloaded: kind == HostPressureKind::Cpu,
        pressure_kind: Some(kind),
        memory_total_bytes: Some(32 * 1024_u64.pow(3)),
        memory_used_bytes: Some(29 * 1024_u64.pow(3)),
        disk_free_bytes: Some(4_200_000_000),
        disk_low: kind == HostPressureKind::Disk,
        waiting_tasks_count: Some(2),
    };
    host_resource_notice_copy(&snap, connected)
}

fn build_parts_showcase(
    fx: &mut FixtureCx,
    state: PartState,
    title_text: &'static str,
    queued: bool,
    out_name: &'static str,
) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    let theme = fx.theme;
    let scroll = ScrollHandle::new();
    Box::new(move || {
        let mut list = card_panel(palette, "Nara 공통 부품 21개").gap(px(space::S3U));
        let shell_demo = nara_shell(
            NaraShellFrame {
                sidebar: Some(div().p(px(space::S2U)).child("앱 틀").into_any_element()),
                sidebar_width_px: nara_layout::SIDEBAR_NARROW_PX,
                main_area: div().p(px(space::S2U)).child(title_text).into_any_element(),
                dock: None,
                state,
                notice_line: (state == PartState::Offline).then(|| "연결 끊김".to_string()),
            },
            palette,
        )
        .h(px(nara_layout::HOST_BAR_HEIGHT_PX + space::S7U));
        let conn_line_state = match state {
            PartState::Waiting | PartState::Running => NaraConnectionLineState::Reconnecting {
                host_name: Some("이 Mac".into()),
                received_until: Some("10:12:00".into()),
            },
            _ => NaraConnectionLineState::Disconnected {
                received_until: Some("10:12:00".into()),
                reconnect_label: "다시 연결".into(),
            },
        };
        let conn_line_demo =
            nara_connection_line_for_lang(&conn_line_state, NaraDisplayLang::Ko, palette, None);
        let switch_demo = div()
            .flex()
            .items_center()
            .gap(px(space::S2U))
            .child(nara_toggle_switch(
                "gallery-nara-pin-on",
                true,
                true,
                palette,
            ))
            .child(nara_toggle_switch(
                "gallery-nara-pin-off",
                false,
                false,
                palette,
            ));
        let dock_demo = nara_thread_dock(
            div().child("스레드 도크").into_any_element(),
            nara_layout::THREAD_DOCK_WIDTH_MIN_PX,
            palette,
        )
        .h(px(nara_layout::HOST_BAR_HEIGHT_PX + space::S6U));
        let steps = [
            NaraFlowStep {
                label: "준비".into(),
                owner: "Nara".into(),
                state: PartState::Done,
            },
            NaraFlowStep {
                label: "구현".into(),
                owner: "Claude".into(),
                state: PartState::Running,
            },
            NaraFlowStep {
                label: "확인".into(),
                owner: "나".into(),
                state: PartState::Waiting,
            },
        ];

        list = list
            .child(shell_demo)
            .child(nara_head(
                NaraHead {
                    title: title_text.into(),
                    actions: vec!["Diff".into(), "옆 칸".into()],
                    has_more: true,
                    state,
                    show_brand: false,
                    left_inset_px: nara_layout::ZERO_PX,
                },
                palette,
            ))
            .child(
                nara_dock(
                    NaraDockPanel {
                        title: "옆 칸".into(),
                        body: div()
                            .p(px(space::S2U))
                            .child("요약 보기")
                            .into_any_element(),
                        state,
                        width_px: nara_layout::DOCK_WIDTH_PX,
                    },
                    palette,
                )
                .h(px(nara_layout::HOST_BAR_HEIGHT_PX + space::S8U)),
            )
            .child(nara_sheet(
                NaraSheet {
                    title: "확인".into(),
                    body: "이 작업을 계속할까요?".into(),
                    primary_label: Some("계속".into()),
                    secondary_label: Some("취소".into()),
                    state,
                    is_alert: true,
                },
                palette,
            ))
            .child(nara_msg(
                NaraMessage {
                    author: "Nara".into(),
                    body: title_text.into(),
                    is_user: queued,
                    is_queued: queued,
                    is_running: state == PartState::Running,
                    verification: Some("확인함".into()),
                    state,
                    lang: NaraDisplayLang::Ko,
                    queued_actions_slot: None,
                },
                palette,
            ))
            .child(nara_input(
                NaraInputBar {
                    placeholder: "무엇을 도울까요?".into(),
                    value: String::new(),
                    recipient: "Nara".into(),
                    model: "기본 모델".into(),
                    suggestion: Some("변경 내용을 요약해 줘".into()),
                    state,
                    lang: NaraDisplayLang::Ko,
                    editor_slot: None,
                    actions_slot: None,
                },
                palette,
            ))
            .child(nara_ask(
                NaraAskCard {
                    question: "PR을 만들까요?".into(),
                    body: "변경 파일 4개를 반영합니다.".into(),
                    progress: Some("1/3".into()),
                    primary_label: "승인".into(),
                    secondary_label: "취소".into(),
                    state,
                    summary_when_done: Some("승인함".into()),
                    body_slot: None,
                    actions_slot: None,
                },
                palette,
            ))
            .child(nara_run(
                NaraRunLine {
                    actor: "Nara".into(),
                    summary: "테스트 실행 중".into(),
                    timestamp: "방금".into(),
                    state,
                },
                palette,
            ))
            .child(nara_flow(&steps, palette))
            .child(nara_out(
                NaraOutputTile {
                    name: out_name.into(),
                    creator: "Nara".into(),
                    size_label: "12 KB".into(),
                    status_tag: Some("초안".into()),
                    state,
                },
                palette,
            ))
            .child(nara_note(
                NaraNote {
                    title: "알림".into(),
                    reason: title_text.into(),
                    action_label: "보기".into(),
                    state,
                },
                palette,
            ))
            .child(nara_row(
                NaraRow {
                    title: title_text.into(),
                    subtitle: "프로젝트".into(),
                    trailing: "2".into(),
                    state: RowState::Selected,
                    waiting: true,
                    part_state: state,
                    trailing_slot: None,
                },
                palette,
            ))
            .child(nara_view(
                NaraViewFrame {
                    title: "미리보기".into(),
                    body: div().child("내용").into_any_element(),
                    quote_label: "인용".into(),
                    state,
                    lang: NaraDisplayLang::Ko,
                },
                palette,
            ))
            .child(nara_sift(
                NaraSiftCard {
                    title: title_text.into(),
                    reason: "동일한 패턴".into(),
                    remaining: 3,
                    ai_guess: true,
                    state,
                    lang: NaraDisplayLang::Ko,
                },
                palette,
            ))
            .child(nara_sent(
                NaraSentRow {
                    recipient: "팀".into(),
                    summary: "요약 전달".into(),
                    delivery_status: "보냄".into(),
                    action_label: "취소".into(),
                    state,
                },
                palette,
            ))
            .child(nara_hist(
                NaraHistRow {
                    timestamp: "14:00".into(),
                    summary: "설정 변경".into(),
                    actor: "나".into(),
                    revertable: state != PartState::Offline,
                    non_revert_reason: Some("연결 끊김".into()),
                    state,
                    lang: NaraDisplayLang::Ko,
                },
                palette,
            ))
            .child(nara_num(
                NaraNumCard {
                    label: "토큰 사용".into(),
                    value: (state != PartState::Empty).then(|| "64".into()),
                    unit: "%".into(),
                    comparison: "어제보다 4% 증가".into(),
                    limit_ratio: Some(0.64),
                    measured_at: Some("14:00 측정".into()),
                    state,
                    lang: NaraDisplayLang::Ko,
                },
                palette,
            ))
            .child(nara_cal(
                NaraCalItem {
                    day_label: "26일".into(),
                    time_label: "15:00".into(),
                    summary: "정기 점검".into(),
                    state,
                },
                palette,
            ))
            .child(nara_pick(
                NaraPickMenu {
                    search_placeholder: "검색".into(),
                    options: if state == PartState::Empty {
                        Vec::new()
                    } else {
                        vec![("모델 A".into(), true), ("모델 B".into(), false)]
                    },
                    state,
                    lang: NaraDisplayLang::Ko,
                },
                palette,
            ))
            .child(nara_form(
                NaraFormRow {
                    label: "표시 언어".into(),
                    value: "한국어".into(),
                    error: (state == PartState::Failed).then(|| "저장 실패".into()),
                    summary_sentence: Some("변경 즉시 적용합니다.".into()),
                    state,
                },
                palette,
            ))
            .child(conn_line_demo)
            .child(switch_demo)
            .child(dock_demo)
            .child(nara_stop(
                NaraStopControl {
                    scope_label: "이 작업".into(),
                    stop_all: false,
                    outcome_summary: Some(format!("부품 {}개", NaraPartId::ALL.len())),
                    state,
                    lang: NaraDisplayLang::Ko,
                    actions_slot: None,
                },
                palette,
            ));

        centered_scroll("gallery-nara-parts", &scroll, theme, list)
    })
}

fn parts_typical(fx: &mut FixtureCx) -> GalleryView {
    build_parts_showcase(fx, PartState::Idle, "대화 제목", false, "summary.md")
}

fn parts_empty(fx: &mut FixtureCx) -> GalleryView {
    build_parts_showcase(fx, PartState::Empty, "비어 있음", false, "summary.md")
}

fn parts_dense(fx: &mut FixtureCx) -> GalleryView {
    build_parts_showcase(fx, PartState::Waiting, "많은 항목", true, "install.sh")
}

fn parts_long_text(fx: &mut FixtureCx) -> GalleryView {
    build_parts_showcase(fx, PartState::Idle, LONG_LABEL, false, "report.md")
}

fn parts_blocked(fx: &mut FixtureCx) -> GalleryView {
    let fx_theme = fx.theme;
    let palette = ThemePalette::for_mode(fx_theme);
    let scroll = ScrollHandle::new();
    Box::new(move || {
        let notice = sample_host_notice(HostPressureKind::Disk, true).expect("disk notice");
        let panel = card_panel(palette, "차단 상태")
            .child(nara_host_notice_box(&notice, NaraDisplayLang::Ko, palette))
            .child(nara_host_notice_bar(&notice, NaraDisplayLang::Ko, palette))
            .child(nara_note(
                NaraNote {
                    title: "연결 끊김".into(),
                    reason: "서버와 다시 연결 중입니다.".into(),
                    action_label: "다시 시도".into(),
                    state: PartState::Failed,
                },
                palette,
            ));
        centered_scroll("gallery-nara-parts-blocked", &scroll, fx_theme, panel)
    })
}

fn parts_busy(fx: &mut FixtureCx) -> GalleryView {
    build_parts_showcase(fx, PartState::Running, "실행 중", false, "output.log")
}

fn build_shell_view(
    fx: &mut FixtureCx,
    state: PartState,
    title: &'static str,
    show_pip: bool,
    pressure: Option<HostPressureKind>,
    notice_line: Option<&'static str>,
) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    let theme = fx.theme;
    let scroll = ScrollHandle::new();
    let pip_collapsed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    Box::new(move || {
        let counts = FilterCapsuleCounts {
            all: 6,
            running: 2,
            waiting: 1,
            unread: 2,
        };
        let sidebar = div()
            .w_full()
            .h_full()
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .p(px(space::S2U))
            .child(crate::ui_components::nara::render_nara_brand_mark(
                palette, true,
            ))
            .child(nara_filter_capsule_grid(
                ConversationFilter::All,
                Some(ConversationFilter::Running),
                counts,
                NaraDisplayLang::Ko,
                palette,
            ))
            .child(nara_row(
                NaraRow {
                    title: title.into(),
                    subtitle: "진행 중".into(),
                    trailing: "1".into(),
                    state: RowState::Selected,
                    waiting: true,
                    part_state: state,
                    trailing_slot: None,
                },
                palette,
            ))
            .into_any_element();

        let servers = sample_servers();
        let mut overview = div().w_full().flex().flex_col().gap(px(space::S2U));
        if let Some(kind) = pressure
            && let Some(notice) = sample_host_notice(kind, state != PartState::Offline)
        {
            overview = overview.child(nara_host_notice_box(&notice, NaraDisplayLang::Ko, palette));
        }
        overview = overview.child(nara_running_servers_section(
            &servers,
            false,
            NaraDisplayLang::Ko,
            palette,
        ));
        let pip = show_pip.then(|| {
            let toggle_flag = std::sync::Arc::clone(&pip_collapsed);
            NaraPipSpec {
                device_name: "Pixel 10".into(),
                device_kind: "에뮬레이터".into(),
                user_collapsed: pip_collapsed.load(std::sync::atomic::Ordering::Relaxed),
                body: Some(
                    div()
                        .p(px(space::S2U))
                        .text_color(rgb(palette.fg3))
                        .child("실시간 화면")
                        .into_any_element(),
                ),
                on_toggle: Some(std::sync::Arc::new(move |window, _cx| {
                    let prev = toggle_flag.load(std::sync::atomic::Ordering::Relaxed);
                    toggle_flag.store(!prev, std::sync::atomic::Ordering::Relaxed);
                    window.refresh();
                })),
            }
        });
        let dock = nara_rstack_with_pip(
            overview.into_any_element(),
            pip,
            nara_layout::PIP_MIN_STACK_HEIGHT_PX + space::S9U,
            nara_layout::HOST_BAR_HEIGHT_PX + space::S8U,
            nara_layout::ZERO_PX,
            palette,
        )
        .into_any_element();

        let main_area = div()
            .w_full()
            .h_full()
            .flex()
            .flex_col()
            .child(nara_head(
                NaraHead {
                    title: title.into(),
                    actions: Vec::new(),
                    has_more: false,
                    state,
                    show_brand: false,
                    left_inset_px: nara_layout::ZERO_PX,
                },
                palette,
            ))
            .child(div().flex_1().p(px(space::S3U)).child(nara_msg(
                NaraMessage {
                    author: "Nara".into(),
                    body: title.into(),
                    is_user: false,
                    is_queued: false,
                    is_running: state == PartState::Running,
                    verification: None,
                    state,
                    lang: NaraDisplayLang::Ko,
                    queued_actions_slot: None,
                },
                palette,
            )))
            .into_any_element();

        let shell = nara_shell(
            NaraShellFrame {
                sidebar: Some(sidebar),
                sidebar_width_px: nara_layout::SIDEBAR_NARROW_PX,
                main_area,
                dock: Some(dock),
                state,
                notice_line: notice_line.map(str::to_string),
            },
            palette,
        )
        .h(px(nara_layout::PIP_MIN_STACK_HEIGHT_PX));

        centered_scroll("gallery-nara-shell", &scroll, theme, shell)
    })
}

fn shell_typical(fx: &mut FixtureCx) -> GalleryView {
    build_shell_view(fx, PartState::Idle, "Nara 대화", false, None, None)
}

fn shell_empty(fx: &mut FixtureCx) -> GalleryView {
    build_shell_view(
        fx,
        PartState::Empty,
        "첫 일을 맡겨 보세요",
        false,
        None,
        None,
    )
}

fn shell_dense(fx: &mut FixtureCx) -> GalleryView {
    build_shell_view(
        fx,
        PartState::Running,
        "복잡한 작업",
        true,
        Some(HostPressureKind::Memory),
        None,
    )
}

fn shell_long_text(fx: &mut FixtureCx) -> GalleryView {
    build_shell_view(fx, PartState::Idle, LONG_LABEL, false, None, None)
}

fn shell_blocked(fx: &mut FixtureCx) -> GalleryView {
    build_shell_view(
        fx,
        PartState::Offline,
        "연결 대기",
        false,
        Some(HostPressureKind::Disk),
        Some("서버와 연결이 끊어졌습니다"),
    )
}

fn shell_busy(fx: &mut FixtureCx) -> GalleryView {
    build_shell_view(
        fx,
        PartState::Running,
        "빌드 실행 중",
        true,
        Some(HostPressureKind::Cpu),
        None,
    )
}
