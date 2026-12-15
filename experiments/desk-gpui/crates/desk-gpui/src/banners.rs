use desk_protocol::{
    AbortTarget, Capabilities, CapabilityId, CapabilityState, CapabilityUnavailableReason, HostMode,
};
use gpui::{
    Div, FontWeight, Hsla, InteractiveElement, ParentElement, Styled, div, prelude::*, px, rgb,
    rgba,
};

use crate::cli::DEFAULT_REMOTE_ATTACH_PORT;
use crate::icons::{IconName, icon_svg};
use crate::remote_attach::{RemoteAttachProgress, RemoteAttachStepState};
use crate::surface_state::{ConnectionHealth, HostModeState, PinnedAbortEntry, RequestBanner};
use crate::theme::dim;
use crate::theme::{
    StatusTone, ThemePalette, danger_pill_colors, primary_action_style, radius, space, status_pill,
    transparent, type_scale,
};

/// Badge copy shown whenever a Mac-local-only feature is disabled in remote VM mode.
pub const REMOTE_LOCAL_ONLY_BADGE: &str = "원격 VM 모드에서 비활성 (로컬 전용)";

/// Renders the compact pill badge for Mac-local-only features disabled in remote VM mode.
pub fn render_remote_local_only_badge(palette: &'static ThemePalette) -> Div {
    let (fg, bg, border) = palette.badge_colors(StatusTone::Refusal);
    div()
        .relative()
        .flex_shrink_0()
        .px(px(space::legacy::PX9))
        .py(px(space::legacy::PX3))
        .rounded(px(radius::PILL))
        .bg(bg)
        .border_1()
        .border_color(border)
        .text_size(px(type_scale::XS2))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(fg)
        .whitespace_nowrap()
        .child(REMOTE_LOCAL_ONLY_BADGE)
}

/// Renders the `<=15s` disconnect banner (`"연결 끊김 — hh:mm:ss 기준"`) when offline.
pub fn render_disconnect_banner(
    connection: &ConnectionHealth,
    palette: &'static ThemePalette,
    on_reconnect: impl Fn() + 'static,
) -> Option<Div> {
    let headline = connection.disconnect_banner_text()?;
    let (action_bg, action_fg) = primary_action_style(palette, true);
    let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);

    let detail = connection
        .disconnect_reason
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(|r| format!("상태를 바꾸는 버튼이 잠겼습니다 · {r}"))
        .unwrap_or_else(|| "상태를 바꾸는 버튼이 잠겼습니다 · 연결을 확인해 주세요.".to_string());

    Some(
        div()
            .relative()
            .w_full()
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_between()
            .flex_wrap()
            .gap(px(space::S2_5U))
            .px(px(space::S4U))
            .py(px(space::legacy::PX9))
            .bg(danger_bg)
            .border_b_1()
            .border_color(danger_border)
            .shadow(palette.lift_1())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(space::legacy::PX9))
                    .min_w(px(dim::legacy::D200))
                    .max_w_full()
                    .flex_grow()
                    .child(div().flex_shrink_0().child(icon_svg(
                        IconName::Alert,
                        15.0,
                        Hsla::from(danger_fg),
                    )))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(space::S0_5U))
                            .child(
                                div()
                                    .text_size(px(type_scale::UI))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(danger_fg)
                                    .child(headline),
                            )
                            .child(
                                div()
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.text_secondary))
                                    .child(detail),
                            ),
                    ),
            )
            .child(
                div()
                    .id("disconnect-banner-reconnect-btn")
                    .relative()
                    .flex_shrink_0()
                    .px(px(space::S3U))
                    .py(px(space::S1_5U))
                    .rounded(px(radius::MD))
                    .bg(action_bg)
                    .hover(|s| s.shadow(palette.lift_2()))
                    .active(|s| s.shadow(palette.lift_1()))
                    .shadow(palette.lift_1())
                    .text_color(action_fg)
                    .text_size(px(type_scale::legacy::T11_5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .on_click(move |_, _, _| on_reconnect())
                    .child("다시 붙기"),
            ),
    )
}

/// Renders the global Host Mode banner (`boot-hold` / `quarantine` / `adopting`).
pub fn render_host_mode_banner(
    host_mode: &HostModeState,
    connected: bool,
    palette: &'static ThemePalette,
    on_resume: impl Fn() + 'static,
) -> Option<Div> {
    match host_mode.mode {
        HostMode::Normal => None,
        HostMode::BootHold => {
            let (fg, bg, border) = palette.badge_colors(StatusTone::Needs);
            let (action_bg, action_fg) =
                primary_action_style(palette, connected && !host_mode.resume_in_flight);
            let can_click = connected && host_mode.can_resume && !host_mode.resume_in_flight;
            let resume_label = if host_mode.resume_in_flight {
                "재개 요청 중…"
            } else {
                "▶ 재개"
            };
            let mut banner = div()
                .relative()
                .w_full()
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap(px(space::S3U))
                .px(px(space::S4U))
                .py(px(space::S2_5U))
                .bg(bg)
                .border_b_1()
                .border_color(border)
                .shadow(palette.lift_1())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(space::S2_5U))
                        .min_w(px(dim::legacy::D200))
                        .max_w_full()
                        .flex_grow()
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(type_scale::legacy::T13))
                                .font_weight(FontWeight::BOLD)
                                .text_color(fg)
                                .child("⏸"),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(space::S0_5U))
                                .child(
                                    div()
                                        .text_size(px(type_scale::UI))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.fg))
                                        .child("재부팅 뒤 멈춰 있습니다 — 사람이 한 번 재개해야 합니다"),
                                )
                                .child(
                                    div()
                                        .text_size(px(type_scale::XS2))
                                        .text_color(rgb(palette.fg2))
                                        .child("조회·취소·QA 승인은 됩니다. 새 작업 시작·봇 복구·루틴·미디어 되묻기는 재개 전까지 멈춰 있습니다."),
                                )
                                .when_some(host_mode.resume_error.clone(), |d, err| {
                                    d.child(
                                        div()
                                            .text_size(px(type_scale::XS2))
                                            .text_color(rgb(palette.failed))
                                            .child(format!("재개 오류: {err}")),
                                    )
                                }),
                        ),
                );
            if host_mode.can_resume {
                banner = banner.child(
                    div()
                        .id("host-mode-resume-btn")
                        .flex_shrink_0()
                        .px(px(space::S3_5U))
                        .py(px(space::S1_5U))
                        .rounded(px(radius::MD))
                        .bg(action_bg)
                        .when(can_click, |d| {
                            d.cursor_pointer()
                                .hover(|s| s.shadow(palette.lift_2()))
                                .active(|s| s.shadow(palette.lift_1()))
                        })
                        .shadow(palette.lift_1())
                        .text_color(action_fg)
                        .text_size(px(type_scale::legacy::T12))
                        .font_weight(FontWeight::SEMIBOLD)
                        .whitespace_nowrap()
                        .on_click(move |_, _, _| {
                            if can_click {
                                on_resume();
                            }
                        })
                        .child(resume_label),
                );
            }
            Some(banner)
        }
        HostMode::Quarantine => {
            let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
            let reason = host_mode
                .reason
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("데이터 볼륨 결속이 어긋났거나 모드 파일을 읽을 수 없습니다.");
            Some(
                div()
                    .relative()
                    .w_full()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(space::S3U))
                    .px(px(space::S4U))
                    .py(px(space::S2_5U))
                    .bg(danger_bg)
                    .border_b_1()
                    .border_color(danger_border)
                    .shadow(palette.lift_1())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(space::S2_5U))
                            .min_w(px(dim::legacy::D200))
                            .max_w_full()
                            .flex_grow()
                            .child(div().flex_shrink_0().child(icon_svg(
                                IconName::Alert,
                                15.0,
                                Hsla::from(danger_fg),
                            )))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(space::S0_5U))
                                    .child(
                                        div()
                                            .text_size(px(type_scale::UI))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(danger_fg)
                                            .child("격리 (읽기 전용) — 데이터 볼륨이 이 기계의 것이 아닙니다"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(type_scale::XS2))
                                            .text_color(rgb(palette.fg2))
                                            .child(format!(
                                                "{reason} 재개로는 풀리지 않으며 VM 터미널에서 `agentflow host adopt`로만 풉니다."
                                            )),
                                    ),
                            ),
                    )
                    .child(div().flex_shrink_0().child(status_pill(
                        palette,
                        "⊘",
                        "읽기 전용",
                        StatusTone::Failed,
                    ))),
            )
        }
        HostMode::Adopting => {
            let (fg, bg, border) = palette.badge_colors(StatusTone::Refusal);
            Some(
                div()
                    .relative()
                    .w_full()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(space::S3U))
                    .px(px(space::S4U))
                    .py(px(space::S2_5U))
                    .bg(bg)
                    .border_b_1()
                    .border_color(border)
                    .shadow(palette.lift_1())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(space::S2_5U))
                            .min_w(px(dim::legacy::D200))
                            .max_w_full()
                            .flex_grow()
                            .child(div().flex_shrink_0().child(icon_svg(IconName::Shield, 15.0, fg)))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(space::S0_5U))
                                    .child(
                                        div()
                                            .text_size(px(type_scale::UI))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(fg)
                                            .child("받는 중 (adopting) — 복원 정화 완료 대기"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(type_scale::XS2))
                                            .text_color(rgb(palette.fg2))
                                            .child("VM 터미널에서 `agentflow host adopt --commit`을 완료하면 재개 대기로 올라옵니다."),
                                    ),
                            ),
                    )
                    .child(div().flex_shrink_0().child(status_pill(
                        palette,
                        "●",
                        "받는 중",
                        StatusTone::Refusal,
                    ))),
            )
        }
    }
}

/// Renders one Model 12 pinned abort request banner matching `ds-remote.html`.
pub fn render_abort_request_banner(
    entry: &PinnedAbortEntry,
    connected: bool,
    palette: &'static ThemePalette,
    on_retry: impl Fn(String, AbortTarget) + 'static,
) -> Option<Div> {
    let headline = entry.banner.headline()?;
    let detail = entry.banner.detail().unwrap_or("");
    let target = entry.pinned_target.clone();
    let target_desc = match &target {
        AbortTarget::Run { run, .. } => format!("겨누는 대상 {run} · {}", entry.card_key),
        AbortTarget::Request { request_id, .. } => {
            format!("겨누는 대상 요청 {request_id} · {}", entry.card_key)
        }
    };

    let (tone, leading_glyph, is_unknown_unfilled) = match &entry.banner {
        RequestBanner::Requesting { .. } => (StatusTone::Running, "◐", false),
        RequestBanner::Accepted { .. } => (StatusTone::Done, "✓", false),
        RequestBanner::AbortingPendingDurability { .. } => (StatusTone::Needs, "⏸", false),
        RequestBanner::Unknown { .. } => (StatusTone::Idle, "ⓘ", true),
        RequestBanner::Rejected { .. } => (StatusTone::Refusal, "⊘", false),
        RequestBanner::None => return None,
    };

    let (fg, bg, border) = if is_unknown_unfilled {
        (
            Hsla::from(rgb(palette.fg2)),
            transparent(),
            rgba(palette.line2),
        )
    } else {
        palette.badge_colors(tone)
    };

    let show_retry = matches!(
        entry.banner,
        RequestBanner::Unknown { .. } | RequestBanner::Rejected { .. }
    );
    let card_key_owned = entry.card_key.clone();
    let target_for_retry = target.clone();
    let (action_bg, action_fg) = primary_action_style(palette, connected);

    let mut row = div()
        .relative()
        .w_full()
        .px(px(space::S3_5U))
        .py(px(space::S3U))
        .rounded(px(radius::LG))
        .bg(bg)
        .border_1()
        .border_color(border)
        .when(!is_unknown_unfilled, |d| d.shadow(palette.lift_1()))
        .flex()
        .items_start()
        .justify_between()
        .flex_wrap()
        .gap(px(space::S3U))
        .child(
            div()
                .min_w(px(dim::legacy::D200))
                .max_w_full()
                .flex_grow()
                .flex()
                .items_start()
                .gap(px(space::S2_5U))
                .child(
                    div()
                        .pt(px(space::legacy::PX1))
                        .flex_shrink_0()
                        .text_size(px(type_scale::legacy::T13))
                        .font_weight(FontWeight::BOLD)
                        .text_color(fg)
                        .child(leading_glyph),
                )
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .gap(px(space::S1U))
                        .child(
                            div()
                                .text_size(px(type_scale::UI))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(fg)
                                .child(headline),
                        )
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T11_5))
                                .text_color(rgb(palette.fg2))
                                .child(detail),
                        )
                        .child(
                            div()
                                .mt(px(space::S0_5U))
                                .w_full()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .child(
                                    div()
                                        .max_w_full()
                                        .min_w_0()
                                        .truncate()
                                        .px(px(space::S2U))
                                        .py(px(space::legacy::PX2_5))
                                        .rounded(px(radius::SM))
                                        .bg(rgb(palette.sunk))
                                        .border_1()
                                        .border_color(rgba(palette.line))
                                        .font_family(crate::theme::MONO_FONT_FAMILY)
                                        .text_size(px(type_scale::legacy::T10_5))
                                        .text_color(rgb(palette.fg3))
                                        .child(target_desc),
                                ),
                        ),
                ),
        );

    if show_retry {
        row = row.child(
            div()
                .id(gpui::SharedString::from(format!(
                    "abort-retry-{}",
                    entry.card_key
                )))
                .flex_shrink_0()
                .whitespace_nowrap()
                .px(px(space::S3U))
                .py(px(space::S1_5U))
                .rounded(px(radius::MD))
                .bg(action_bg)
                .when(connected, |d| {
                    d.cursor_pointer()
                        .hover(|s| s.shadow(palette.lift_2()))
                        .active(|s| s.shadow(palette.lift_1()))
                })
                .shadow(palette.lift_1())
                .text_color(action_fg)
                .text_size(px(type_scale::legacy::T11_5))
                .font_weight(FontWeight::SEMIBOLD)
                .whitespace_nowrap()
                .on_click(move |_, _, _| {
                    if connected {
                        on_retry(card_key_owned.clone(), target_for_retry.clone());
                    }
                })
                .child("같은 대상으로 다시 누르기"),
        );
    }

    Some(row)
}

fn truncate_remote_label(raw: &str, max_chars: usize) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "미지정".to_string();
    }
    let mut chars = trimmed.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

/// Renders the 4-step Remote Attach progress/error card matching `screen-remote.html`.
#[cfg(any(feature = "gallery", all(unix, feature = "test-support")))]
pub fn render_remote_attach_card(
    progress: &RemoteAttachProgress,
    palette: &'static ThemePalette,
    on_retry: impl Fn() + 'static,
) -> Div {
    render_remote_attach_card_with_local_switch(progress, palette, on_retry, None)
}

pub fn render_remote_attach_card_with_local_switch(
    progress: &RemoteAttachProgress,
    palette: &'static ThemePalette,
    on_retry: impl Fn() + 'static,
    on_switch_local: Option<Box<dyn Fn()>>,
) -> Div {
    let (action_bg, action_fg) = primary_action_style(palette, true);
    let remote_port = progress.remote_port.unwrap_or(DEFAULT_REMOTE_ATTACH_PORT);
    let port_desc = progress
        .local_port
        .map(|p| format!("127.0.0.1:{p} → VM 붙기 포트({remote_port})"))
        .unwrap_or_else(|| format!("빈 로컬 포트 → VM 붙기 포트({remote_port})"));
    let dest_step_desc = if progress.destination.trim().is_empty() {
        "목적지 미지정 · tailnet 안".to_string()
    } else {
        format!(
            "{} · tailnet 안",
            truncate_remote_label(&progress.destination, 38)
        )
    };
    let subtitle_dest = if progress.destination.trim().is_empty() {
        "목적지 미지정".to_string()
    } else {
        progress.destination.clone()
    };
    let (header_glyph, header_tone) = if progress.failed_stage().is_some() {
        ("!", StatusTone::Failed)
    } else if matches!(
        (
            &progress.step_destination,
            &progress.step_issue_code,
            &progress.step_forward,
            &progress.step_verify_exchange,
        ),
        (
            RemoteAttachStepState::Done,
            RemoteAttachStepState::Done,
            RemoteAttachStepState::Done,
            RemoteAttachStepState::Done,
        )
    ) {
        ("✓", StatusTone::Done)
    } else {
        ("●", StatusTone::Running)
    };
    let header_pill_label = format!(
        "원격 VM · {}",
        truncate_remote_label(&progress.destination, 24)
    );

    let steps: [(&str, &str, String, &RemoteAttachStepState); 4] = [
        (
            "1",
            "목적지 확인",
            dest_step_desc,
            &progress.step_destination,
        ),
        (
            "2",
            "일회용 코드 받기",
            "포워드 전용 키로 한 번 · 120초 · 한 번만".to_string(),
            &progress.step_issue_code,
        ),
        ("3", "포워드 올리기", port_desc, &progress.step_forward),
        (
            "4",
            "같은 서버인지 확인한 뒤 코드 보내기",
            "인스턴스 번호와 판이 2단계의 값과 같을 때만".to_string(),
            &progress.step_verify_exchange,
        ),
    ];

    let mut card = div()
        .relative()
        .w_full()
        .max_w(px(dim::legacy::D540))
        .p(px(space::S5U))
        .rounded(px(radius::XL))
        .bg(rgb(palette.s1))
        .border_1()
        .border_color(rgba(palette.line2))
        .shadow(palette.lift_3())
        .flex()
        .flex_col()
        .gap(px(space::S3U))
        .child(
            div()
                .flex_shrink_0()
                .w_full()
                .min_w_0()
                .flex()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap(px(space::S2U))
                .child(
                    div()
                        .min_w(px(dim::legacy::D160))
                        .max_w_full()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .gap(px(space::S0_5U))
                        .child(
                            div()
                                .text_size(px(type_scale::TITLE))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg))
                                .child("원격 서버에 붙기"),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .truncate()
                                .font_family(crate::theme::MONO_FONT_FAMILY)
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg3))
                                .child(format!("{subtitle_dest} · 포워드 전용 키")),
                        ),
                )
                .child(div().flex_shrink_0().child(status_pill(
                    palette,
                    header_glyph,
                    header_pill_label,
                    header_tone,
                ))),
        );

    for (num, title, desc, state) in steps {
        let (badge_glyph, badge_label, tone, err_msg) = match state {
            RemoteAttachStepState::Pending => ("○", "대기", StatusTone::Idle, None),
            RemoteAttachStepState::Active => ("●", "진행 중", StatusTone::Running, None),
            RemoteAttachStepState::Done => ("✓", "완료", StatusTone::Done, None),
            RemoteAttachStepState::Failed(msg) => {
                ("!", "실패", StatusTone::Failed, Some(msg.as_str()))
            }
        };
        let (step_fg, step_bg, step_border) = palette.badge_colors(tone);
        let step_glyph = match state {
            RemoteAttachStepState::Failed(_) => "!",
            _ => num,
        };
        let detail_text = err_msg
            .map(|msg| truncate_remote_label(msg, 50))
            .unwrap_or(desc);
        card = card.child(
            div()
                .relative()
                .flex_shrink_0()
                .w_full()
                .px(px(space::S3U))
                .py(px(space::S2_5U))
                .rounded(px(radius::LG))
                .bg(rgb(palette.s2))
                .border_1()
                .border_color(rgba(palette.line))
                .shadow(palette.lift_1())
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S2_5U))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .flex()
                        .items_center()
                        .gap(px(space::S2_5U))
                        .child(
                            div()
                                .size(px(space::legacy::PX22))
                                .flex_shrink_0()
                                .rounded(px(radius::PILL))
                                .bg(step_bg)
                                .border_1()
                                .border_color(step_border)
                                .flex()
                                .items_center()
                                .justify_center()
                                .font_family(crate::theme::MONO_FONT_FAMILY)
                                .text_size(px(type_scale::XS2))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(step_fg)
                                .child(step_glyph),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .gap(px(space::S0_5U))
                                .child(
                                    div()
                                        .text_size(px(type_scale::UI))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.fg))
                                        .child(title),
                                )
                                .child(
                                    div()
                                        .text_size(px(type_scale::XS2))
                                        .text_color(if err_msg.is_some() {
                                            rgb(palette.failed)
                                        } else {
                                            rgb(palette.fg3)
                                        })
                                        .child(detail_text),
                                ),
                        ),
                )
                .child(status_pill(palette, badge_glyph, badge_label, tone)),
        );
    }

    if let Some(notice) = &progress.fallback_prevented_notice {
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        card = card.child(
            div()
                .flex_shrink_0()
                .w_full()
                .px(px(space::S3U))
                .py(px(space::S2_5U))
                .rounded(px(radius::LG))
                .bg(danger_bg)
                .border_1()
                .border_color(danger_border)
                .flex()
                .items_start()
                .gap(px(space::S2U))
                .child(icon_svg(IconName::Alert, 14.0, Hsla::from(danger_fg)))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .text_size(px(type_scale::legacy::T11_5))
                        .text_color(danger_fg)
                        .child(notice.clone()),
                ),
        );
    }

    card.child(
        div()
            .flex_shrink_0()
            .w_full()
            .px(px(space::S3U))
            .py(px(space::legacy::PX9))
            .rounded(px(radius::LG))
            .bg(rgb(palette.sunk))
            .border_1()
            .border_color(rgba(palette.line))
            .flex()
            .items_center()
            .gap(px(space::S2U))
            .child(icon_svg(
                IconName::Shield,
                13.5,
                Hsla::from(rgb(palette.fg3)),
            ))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg3))
                    .child("설치 토큰은 VM 밖으로 나오지 않습니다. 이 기계가 받는 것은 120초짜리 일회용 코드 하나뿐이며, 세션 쿠키는 메모리에만 둡니다."),
            ),
    )
    .child({
        let mut actions = div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(space::S2U))
            .pt(px(space::S0_5U));
        if let Some(switch_local) = on_switch_local {
            actions = actions.child(
                div()
                    .id("remote-attach-switch-local-btn")
                    .px(px(space::S3U))
                    .py(px(space::legacy::PX7))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.s2))
                    .hover(|s| s.bg(rgb(palette.s3)))
                    .border_1()
                    .border_color(rgba(palette.line2))
                    .text_color(rgb(palette.fg))
                    .text_size(px(type_scale::legacy::T12))
                    .font_weight(FontWeight::MEDIUM)
                    .cursor_pointer()
                    .on_click(move |_, _, _| switch_local())
                    .child("이 Mac(로컬)으로 전환"),
            );
        }
        actions.child(
            div()
                .id("remote-attach-retry-btn")
                .px(px(space::S3_5U))
                .py(px(space::legacy::PX7))
                .rounded(px(radius::MD))
                .bg(action_bg)
                .hover(|s| s.shadow(palette.lift_2()))
                .active(|s| s.shadow(palette.lift_1()))
                .shadow(palette.lift_1())
                .text_color(action_fg)
                .text_size(px(type_scale::legacy::T12))
                .font_weight(FontWeight::SEMIBOLD)
                .cursor_pointer()
                .on_click(move |_, _, _| on_retry())
                .child("다시 시도"),
        )
    })
}

/// Renders the remote VM runtime notice bar for Bots, PM, and Home views.
pub fn render_vm_runtime_notice(
    surface_name: &str,
    destination: &str,
    host_mode: HostMode,
    palette: &'static ThemePalette,
) -> Div {
    let mode_detail = match host_mode {
        HostMode::Normal => {
            format!(
                "{surface_name} 실행과 저장소는 원격 VM({destination})에서 돕니다. Mac 로컬 전용 기능은 비활성입니다."
            )
        }
        HostMode::BootHold => {
            format!("{surface_name} — 재개 대기 중이라 새 실행·자동 복구가 잠겨 있습니다.")
        }
        HostMode::Quarantine => {
            format!(
                "{surface_name} — 격리(읽기 전용) 모드입니다. VM에서 `agentflow host adopt`가 필요합니다."
            )
        }
        HostMode::Adopting => {
            format!("{surface_name} — 복원 정화(adopting) 중입니다.")
        }
    };
    div()
        .relative()
        .w_full()
        .flex_shrink_0()
        .px(px(space::S4U))
        .py(px(space::S2U))
        .bg(rgb(palette.s2))
        .border_b_1()
        .border_color(rgba(palette.line))
        .flex()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap(px(space::S2_5U))
        .child(
            div()
                .min_w_0()
                .flex_1()
                .text_size(px(type_scale::legacy::T11_5))
                .text_color(rgb(palette.fg2))
                .child(mode_detail),
        )
        .child(render_remote_local_only_badge(palette))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnavailableCapabilityInfo {
    pub id: CapabilityId,
    pub label_ko: &'static str,
    pub reason: CapabilityUnavailableReason,
    pub reason_ko: &'static str,
}

pub fn capability_label_ko(id: CapabilityId) -> &'static str {
    match id {
        CapabilityId::OncallRepro => "문제 재현",
        CapabilityId::AutomationsImport => "자동화 가져오기",
        CapabilityId::AutomationsStarter => "자동화 시작 템플릿",
        CapabilityId::AutomationsTemplates => "자동화 템플릿",
        CapabilityId::AutomationsUpcoming => "예정 자동화",
        CapabilityId::AutomationsPowerGate => "자동화 전력 게이트",
        CapabilityId::ChannelsDelivery => "채널 메시지 전달",
        CapabilityId::ConnectorsRuntime => "외부 커넥터 실행",
        CapabilityId::FactorySetType => "팩토리 유형 변경",
        CapabilityId::FactoryFollowUps => "팩토리 후속 작업",
        CapabilityId::BotsBrowser => "봇 내장 브라우저",
        CapabilityId::BotsComputerControl => "봇 컴퓨터 제어",
        CapabilityId::BotsTemplates => "봇 템플릿 갤러리",
        CapabilityId::BotsWorkflowDefinitions => "봇 워크플로 정의",
        CapabilityId::AgentConfigDiff => "에이전트 설정 차이 미리보기",
        CapabilityId::QaHeadlessBrowser => "QA 헤드리스 브라우저",
        CapabilityId::QaMobileTooling => "QA 모바일 도구",
        CapabilityId::QaIosSimulatorInput => "QA iOS 시뮬레이터 입력",
        CapabilityId::SessionsSideChat => "사이드 대화",
        CapabilityId::ImagesConnectionTest => "이미지 연결 테스트",
        CapabilityId::AppSelfUpdate => "앱 자체 업데이트",
        CapabilityId::VoiceSpeech => "음성 합성",
        CapabilityId::VoiceLocalStt => "로컬 음성 인식",
        _ => id.id(),
    }
}

pub fn capability_reason_ko(reason: CapabilityUnavailableReason) -> &'static str {
    match reason {
        CapabilityUnavailableReason::NotBuilt => "미지원 기능",
        CapabilityUnavailableReason::UnsupportedPlatform => "현재 플랫폼 미지원",
        CapabilityUnavailableReason::MissingDependency => "필수 도구 미설치",
        CapabilityUnavailableReason::Disabled => "비활성화됨",
    }
}

pub fn collect_unavailable_capabilities(
    caps: Option<&Capabilities>,
    required: &[CapabilityId],
) -> Vec<UnavailableCapabilityInfo> {
    let Some(caps) = caps else {
        return Vec::new();
    };
    required
        .iter()
        .filter_map(|&id| match caps.items.get(id.id()) {
            Some(CapabilityState::Unavailable { reason }) => Some(UnavailableCapabilityInfo {
                id,
                label_ko: capability_label_ko(id),
                reason: *reason,
                reason_ko: capability_reason_ko(*reason),
            }),
            _ => None,
        })
        .collect()
}

pub fn render_surface_capability_banner(
    palette: &'static ThemePalette,
    items: &[UnavailableCapabilityInfo],
) -> Option<Div> {
    if items.is_empty() {
        return None;
    }
    let summary = items
        .iter()
        .map(|it| format!("{} ({})", it.label_ko, it.reason_ko))
        .collect::<Vec<_>>()
        .join(" · ");
    let (fg, bg, border) = palette.badge_colors(StatusTone::Needs);
    Some(
        div()
            .w_full()
            .flex_shrink_0()
            .px(px(space::S4U))
            .py(px(space::S2U))
            .bg(bg)
            .border_b_1()
            .border_color(border)
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(space::S2U))
            .child(
                div()
                    .flex_1()
                    .min_w(px(space::S9U))
                    .flex()
                    .items_center()
                    .gap(px(space::S2U))
                    .child(icon_svg(IconName::Shield, 14.0, fg))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(space::S9U))
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg2))
                            .child(format!("일부 서버 기능 제한: {summary}")),
                    ),
            )
            .child(status_pill(
                palette,
                "▲",
                format!("제한 {}건", items.len()),
                StatusTone::Needs,
            )),
    )
}
