use desk_protocol::{
    AbortTarget, Capabilities, CapabilityId, CapabilityState, CapabilityUnavailableReason, HostMode,
};
use desk_ui_kit::lang_format;
use gpui::{
    App, Div, FontWeight, Hsla, InteractiveElement, ParentElement, Styled, div, prelude::*, px,
    rgb, rgba,
};

use crate::cli::DEFAULT_REMOTE_ATTACH_PORT;
use crate::icons::{IconName, icon_svg};
use crate::remote_attach::{RemoteAttachProgress, RemoteAttachStepState};
use crate::surface_state::{ConnectionHealth, HostModeState, PinnedAbortEntry, RequestBanner};
use crate::theme::dim;
use crate::theme::{
    MONO_FONT_FAMILY, StatusTone, ThemePalette, danger_pill_colors, primary_action_style, radius,
    space, status_pill, transparent, type_scale,
};
use crate::ui_components::nara::NaraDisplayLang;
use crate::ui_components::{
    render_fill_column_compact, render_fill_column_sm, render_primary_button,
    render_secondary_button,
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

pub fn format_disconnect_header_line(connection: &ConnectionHealth) -> Option<String> {
    let headline = connection.disconnect_banner_text()?;
    let detail = disconnect_banner_detail(connection);
    Some(format!("{headline} · {detail}"))
}

pub fn render_connection_status_line(
    connection: &ConnectionHealth,
    host_name: Option<&str>,
    reconnecting: bool,
    palette: &'static ThemePalette,
    on_reconnect: impl Fn() + Send + Sync + 'static,
) -> Option<Div> {
    render_connection_status_line_for_lang(
        connection,
        host_name,
        reconnecting,
        NaraDisplayLang::Ko,
        palette,
        on_reconnect,
    )
}

pub fn render_connection_status_line_for_lang(
    connection: &ConnectionHealth,
    host_name: Option<&str>,
    reconnecting: bool,
    lang: NaraDisplayLang,
    palette: &'static ThemePalette,
    on_reconnect: impl Fn() + Send + Sync + 'static,
) -> Option<Div> {
    if connection.connected {
        return None;
    }
    let received_until = Some(connection.last_connected_at_hms.clone());
    let state = if reconnecting {
        crate::ui_components::nara::NaraConnectionLineState::Reconnecting {
            host_name: host_name.map(str::to_string),
            received_until,
        }
    } else {
        crate::ui_components::nara::NaraConnectionLineState::Disconnected {
            received_until,
            reconnect_label: crate::ui_components::nara::UiCopyKey::ShellStatusReconnectAction
                .text(lang)
                .to_string(),
        }
    };
    Some(crate::ui_components::nara::nara_connection_line_for_lang(
        &state,
        lang,
        palette,
        Some(std::sync::Arc::new(on_reconnect)),
    ))
}

pub fn is_plain_disconnect_error(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "realtime disconnected"
            | "heartbeat timeout"
            | "offline"
            | "not connected"
            | "not connected to nara server"
    ) {
        return true;
    }
    if matches!(
        trimmed,
        "실시간 연결이 끊겼습니다. 서버 상태를 확인한 뒤 다시 연결해 주세요."
            | "서버 응답이 없어 연결이 끊겼습니다. 서버 상태를 확인한 뒤 다시 연결해 주세요."
            | "서버가 응답하지 않아 연결이 거부됐습니다. 서버가 켜져 있는지 확인한 뒤 다시 연결해 주세요."
            | "서버와의 연결이 예기치 않게 끊겼습니다. 서버 상태를 확인한 뒤 다시 연결해 주세요."
            | "서버 연결에 문제가 생겼습니다. 서버 실행 상태를 확인한 뒤 다시 연결해 주세요."
            | "서버 주소를 찾거나 네트워크에 닿을 수 없습니다. 주소와 네트워크 상태를 확인한 뒤 다시 시도해 주세요."
            | "Nara 서버에 연결되지 않았습니다. 서버를 실행한 뒤 다시 연결해 주세요."
            | "연결이 끊겨 새 작업을 시작할 수 없습니다."
    ) {
        return true;
    }
    let is_refused_or_reset = (lower.contains("connection refused")
        || lower.contains("os error 61")
        || lower.contains("econnrefused")
        || lower.contains("connection reset")
        || lower.contains("broken pipe")
        || lower.contains("unexpected eof")
        || lower.contains("connection closed")
        || lower.contains("without closing handshake")
        || lower.contains("os error 54")
        || lower.contains("os error 32")
        || lower.contains("channel closed")
        || lower.contains("connection aborted")
        || lower.contains("network is unreachable")
        || lower.contains("host is unreachable")
        || lower.contains("no route to host")
        || has_raw_tech_marker(&lower))
        && !is_local_server_startup_diagnostic(&lower)
        && !lower.contains("address already in use")
        && !lower.contains("os error 48")
        && !has_http_status_token(&lower, "401")
        && !has_http_status_token(&lower, "403")
        && !has_http_status_token(&lower, "426");
    is_refused_or_reset
}

pub fn is_actionable_connection_error(raw: &str) -> bool {
    let trimmed = raw.trim();
    !trimmed.is_empty() && !is_plain_disconnect_error(trimmed)
}

pub(crate) const ADOPT_RETIRED_HOST_COMMAND: &str =
    "af-desk-host host adopt --original-retired <원래 컴퓨터 번호>";
pub(crate) const CHECK_ADOPT_HOST_COMMAND: &str = "af-desk-host host adopt";
pub(crate) const HOLD_EVERYTHING_COMMAND: &str = "af hold --global --pause";
pub(crate) const FINISH_ADOPT_COMMAND: &str = "af-desk-host host adopt --commit";

const CONFIRMED_CLONED_QUARANTINE_REASONS: &[&str] = &["binding mismatch"];

fn is_confirmed_cloned_quarantine_reason(reason: Option<&str>) -> bool {
    reason
        .map(str::trim)
        .is_some_and(|raw| CONFIRMED_CLONED_QUARANTINE_REASONS.contains(&raw))
}

struct HostNote {
    title: &'static str,
    detail: Option<String>,
    commands: &'static [&'static str],
    error: Option<String>,
    pill: Option<(&'static str, &'static str)>,
}

fn host_note(host_mode: &HostModeState) -> Option<HostNote> {
    match host_mode.mode {
        HostMode::Normal => None,
        HostMode::BootHold if host_mode.resume_in_flight => Some(HostNote {
            title: "다시 시작을 요청했어요",
            detail: Some(
                "서버가 새로 켜지는 동안 연결이 잠깐 끊겨요. 멈춘 대화는 이어서 시키면 돼요."
                    .into(),
            ),
            commands: &[],
            error: None,
            pill: None,
        }),
        HostMode::BootHold => Some(HostNote {
            title: "컴퓨터를 다시 켠 뒤 멈춰 있어요",
            detail: Some(
                if host_mode.folded {
                    "새 작업, 봇, 예약은 시작하지 않아요."
                } else {
                    "확인하고 다시 시작하세요. 그동안 새 작업, 봇, 예약은 시작하지 않아요. 내용 보기, 취소, 승인은 할 수 있어요."
                }
                .into(),
            ),
            commands: &[],
            error: host_mode.resume_error.clone(),
            pill: (!host_mode.folded).then_some(("⏸", "멈춤")),
        }),
        HostMode::Quarantine => {
            let reason = host_mode
                .reason
                .as_deref()
                .map(str::trim)
                .filter(|reason| !reason.is_empty());
            let (detail, commands) = if is_confirmed_cloned_quarantine_reason(reason) {
                (
                    "저장 공간이 다른 컴퓨터의 것이에요. 여기서는 풀 수 없어요. 원래 컴퓨터를 없애고, 그 컴퓨터의 GitHub 로그인과 Tailscale 연결도 끊으세요. 그다음 원격 컴퓨터에서 Nara 서버를 멈추고 터미널에서 실행하세요.",
                    &[ADOPT_RETIRED_HOST_COMMAND][..],
                )
            } else {
                (
                    "저장 공간 결속을 확인하지 못했어요. 여기서는 풀 수 없어요. 읽기 실패나 빈 저장 공간 정보 때문일 수 있으니 원래 컴퓨터를 없애지 말고 먼저 저장 공간과 모드 파일을 점검하세요. 복구 사본임이 확인된 경우에만 원격 컴퓨터에서 Nara 서버를 멈추고 터미널에서 확인하세요.",
                    &[CHECK_ADOPT_HOST_COMMAND][..],
                )
            };
            Some(HostNote {
                title: "읽기만 할 수 있어요",
                detail: Some(detail.into()),
                commands,
                error: reason.map(|reason| format!("서버가 알린 이유: {reason}")),
                pill: Some(("⊘", "읽기 전용")),
            })
        }
        HostMode::Adopting => Some(HostNote {
            title: "옮겨 온 데이터를 확인하고 있어요",
            detail: Some(
                "지금은 읽기만 할 수 있어요. 원격 컴퓨터에서 Nara 서버를 멈춘 채로 터미널에서 차례로 실행하면 끝나요."
                    .into(),
            ),
            commands: &[HOLD_EVERYTHING_COMMAND, FINISH_ADOPT_COMMAND],
            error: None,
            pill: Some(("●", "확인 중")),
        }),
    }
}

fn render_host_command(command: &'static str, palette: &'static ThemePalette) -> Div {
    div()
        .max_w_full()
        .px(px(space::S2U))
        .py(px(space::S1U))
        .rounded(px(radius::SM))
        .bg(rgb(palette.sunk))
        .border_1()
        .border_color(rgba(palette.line2))
        .font_family(MONO_FONT_FAMILY)
        .text_size(px(type_scale::XS2))
        .line_height(px(type_scale::LH_XS2))
        .text_color(rgb(palette.fg))
        .child(command)
}

/// Renders the global Host Mode banner (`boot-hold` / `quarantine` / `adopting`).
pub fn render_host_mode_banner(
    host_mode: &HostModeState,
    connected: bool,
    palette: &'static ThemePalette,
    on_resume: impl Fn(&mut App) + 'static,
    on_fold: impl Fn(bool, &mut App) + 'static,
) -> Option<Div> {
    let note = host_note(host_mode)?;
    let tone = match host_mode.mode {
        HostMode::Quarantine => StatusTone::Failed,
        HostMode::Adopting => StatusTone::Refusal,
        HostMode::Normal | HostMode::BootHold => StatusTone::Needs,
    };
    let (fg, bg, border) = palette.badge_colors(tone);
    let icon = match host_mode.mode {
        HostMode::Quarantine => IconName::Alert,
        HostMode::Adopting => IconName::Shield,
        HostMode::Normal | HostMode::BootHold => IconName::Pause,
    };
    let held = host_mode.mode == HostMode::BootHold && !host_mode.resume_in_flight;
    let folded = host_mode.folded;
    let can_resume = held && host_mode.can_resume && connected;
    let text = render_fill_column_compact()
        .child(
            div()
                .text_size(px(type_scale::UI))
                .line_height(px(type_scale::LH_UI))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg))
                .child(note.title),
        )
        .children(note.detail.map(|detail| {
            div()
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg2))
                .child(detail)
        }))
        .children(note.error.map(|error| {
            div()
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.failed))
                .child(error)
        }))
        .when(!note.commands.is_empty(), |column| {
            column.child(
                div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(space::S1U))
                    .pt(px(space::S1U))
                    .children(
                        note.commands
                            .iter()
                            .map(|command| render_host_command(command, palette)),
                    ),
            )
        });
    let mut actions = div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(space::S2U));
    if can_resume {
        actions = actions.child(
            div().id("host-mode-resume-btn").flex_shrink_0().child(
                render_primary_button("host-mode-resume-action", "다시 시작", palette, true)
                    .on_click(move |_, _, cx| on_resume(cx)),
            ),
        );
    }
    if held {
        actions = actions.child(
            render_secondary_button(
                "host-mode-fold-btn",
                if folded {
                    "펼치기"
                } else {
                    "멈춘 채로 두기"
                },
                palette,
            )
            .on_click(move |_, _, cx| on_fold(!folded, cx)),
        );
    }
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
                    .items_start()
                    .gap(px(space::S2_5U))
                    .min_w(px(dim::legacy::D200))
                    .max_w_full()
                    .flex_grow()
                    .flex_basis(px(0.0))
                    .child(div().flex_shrink_0().child(icon_svg(icon, 15.0, fg)))
                    .child(text),
            )
            .children(note.pill.map(|(glyph, label)| {
                div()
                    .flex_shrink_0()
                    .child(status_pill(palette, glyph, label, tone))
            }))
            .when(held, |banner| banner.child(actions)),
    )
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
                    render_fill_column_sm()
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

pub fn is_host_key_mismatch_error(raw: &str) -> bool {
    let lower = raw.to_ascii_lowercase();
    lower.contains("host key verification failed")
        || lower.contains("known_hosts")
        || raw.contains("원격 호스트 키 확인에 실패")
}

fn progress_has_host_key_mismatch(progress: &RemoteAttachProgress) -> bool {
    let step_mismatch = [
        &progress.step_destination,
        &progress.step_issue_code,
        &progress.step_forward,
        &progress.step_verify_exchange,
    ]
    .into_iter()
    .any(|state| matches!(state, RemoteAttachStepState::Failed(msg) if is_host_key_mismatch_error(msg)));
    let notice_mismatch = progress
        .fallback_prevented_notice
        .as_deref()
        .is_some_and(is_host_key_mismatch_error);
    step_mismatch || notice_mismatch
}

pub fn render_remote_attach_card_with_local_switch(
    progress: &RemoteAttachProgress,
    palette: &'static ThemePalette,
    on_retry: impl Fn() + 'static,
    on_switch_local: Option<Box<dyn Fn()>>,
) -> Div {
    render_remote_attach_card_with_actions(progress, palette, on_retry, on_switch_local, None)
}

pub fn render_remote_attach_card_with_actions(
    progress: &RemoteAttachProgress,
    palette: &'static ThemePalette,
    on_retry: impl Fn() + 'static,
    on_switch_local: Option<Box<dyn Fn()>>,
    on_edit_destination: Option<Box<dyn Fn()>>,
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
        let detail_text = err_msg.map(remote_attach_step_error_detail).unwrap_or(desc);
        card = card.child(
            div()
                .relative()
                .flex_shrink_0()
                .w_full()
                .px(px(space::S3U))
                .py(px(space::S2_5U))
                .rounded(px(radius::LG))
                .bg(rgb(palette.s2))
                .border(px(crate::theme::border::HAIRLINE))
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
                                .border(px(crate::theme::border::HAIRLINE))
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
                            render_fill_column_compact()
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
                .border(px(crate::theme::border::HAIRLINE))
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
            .border(px(crate::theme::border::HAIRLINE))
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
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(px(space::S2U))
            .pt(px(space::S0_5U));
        if progress.failed_stage().is_some()
            && !progress_has_host_key_mismatch(progress)
            && let Some(edit_dest) = on_edit_destination
        {
            actions = actions.child(
                div()
                    .id("remote-attach-edit-destination-btn")
                    .px(px(space::S3U))
                    .py(px(space::legacy::PX7))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.s2))
                    .hover(|s| s.bg(rgb(palette.s3)))
                    .border(px(crate::theme::border::HAIRLINE))
                    .border_color(rgba(palette.line2))
                    .text_color(rgb(palette.fg))
                    .text_size(px(type_scale::legacy::T12))
                    .font_weight(FontWeight::MEDIUM)
                    .cursor_pointer()
                    .on_click(move |_, _, _| edit_dest())
                    .child("주소 수정"),
            );
        }
        if let Some(switch_local) = on_switch_local {
            actions = actions.child(
                div()
                    .id("remote-attach-switch-local-btn")
                    .px(px(space::S3U))
                    .py(px(space::legacy::PX7))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.s2))
                    .hover(|s| s.bg(rgb(palette.s3)))
                    .border(px(crate::theme::border::HAIRLINE))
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
            format!("{surface_name}: 컴퓨터를 다시 켠 뒤 멈춰 있어요. 새 작업은 시작하지 않아요.")
        }
        HostMode::Quarantine => {
            format!("{surface_name}: 읽기만 할 수 있어요. 푸는 방법은 위쪽 알림에 있어요.")
        }
        HostMode::Adopting => {
            format!("{surface_name}: 옮겨 온 데이터를 확인하고 있어요. 지금은 읽기만 할 수 있어요.")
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
    pub label: &'static str,
    pub reason: CapabilityUnavailableReason,
    pub reason_label: &'static str,
}

pub fn capability_label(id: CapabilityId, lang: NaraDisplayLang) -> &'static str {
    match id {
        CapabilityId::OncallRepro => lang.text("문제 재현", "Problem reproduction"),
        CapabilityId::AutomationsImport => lang.text("자동화 가져오기", "Automation import"),
        CapabilityId::AutomationsStarter => {
            lang.text("자동화 시작 템플릿", "Automation starter templates")
        }
        CapabilityId::AutomationsTemplates => lang.text("자동화 템플릿", "Automation templates"),
        CapabilityId::AutomationsUpcoming => lang.text("예정 자동화", "Upcoming automations"),
        CapabilityId::AutomationsPowerGate => {
            lang.text("자동화 전력 게이트", "Automation power gate")
        }
        CapabilityId::ChannelsDelivery => lang.text("채널 메시지 전달", "Channel message delivery"),
        CapabilityId::ConnectorsRuntime => {
            lang.text("외부 커넥터 실행", "External connector runtime")
        }
        CapabilityId::FactorySetType => lang.text("팩토리 유형 변경", "Factory type change"),
        CapabilityId::FactoryFollowUps => lang.text("팩토리 후속 작업", "Factory follow-ups"),
        CapabilityId::FactoryRegressionWatch => {
            lang.text("병합 뒤 배포 감시", "Post-merge deploy watch")
        }
        CapabilityId::BotsBrowser => lang.text("봇 내장 브라우저", "Bot built-in browser"),
        CapabilityId::BotsComputerControl => lang.text("봇 컴퓨터 제어", "Bot computer control"),
        CapabilityId::BotsTemplates => lang.text("봇 템플릿 갤러리", "Bot template gallery"),
        CapabilityId::BotsWorkflowDefinitions => {
            lang.text("봇 워크플로 정의", "Bot workflow definitions")
        }
        CapabilityId::AgentConfigDiff => {
            lang.text("에이전트 설정 차이 미리보기", "Agent settings diff preview")
        }
        CapabilityId::QaHeadlessBrowser => lang.text("QA 헤드리스 브라우저", "QA headless browser"),
        CapabilityId::QaMobileTooling => lang.text("QA 모바일 도구", "QA mobile tools"),
        CapabilityId::QaIosSimulatorInput => {
            lang.text("QA iOS 시뮬레이터 입력", "QA iOS Simulator input")
        }
        CapabilityId::SessionsSideChat => lang.text("사이드 대화", "Side chat"),
        CapabilityId::ImagesConnectionTest => {
            lang.text("이미지 연결 테스트", "Image connection test")
        }
        CapabilityId::AppSelfUpdate => lang.text("앱 자체 업데이트", "App self-update"),
        CapabilityId::VoiceSpeech => lang.text("음성 합성", "Speech synthesis"),
        CapabilityId::VoiceLocalStt => lang.text("로컬 음성 인식", "Local speech recognition"),
        _ => id.id(),
    }
}

pub fn capability_reason(
    reason: CapabilityUnavailableReason,
    lang: NaraDisplayLang,
) -> &'static str {
    match reason {
        CapabilityUnavailableReason::NotBuilt => lang.text("미지원 기능", "Not supported"),
        CapabilityUnavailableReason::UnsupportedPlatform => {
            lang.text("현재 플랫폼 미지원", "Not supported on this platform")
        }
        CapabilityUnavailableReason::MissingDependency => {
            lang.text("필수 도구 미설치", "Required tool not installed")
        }
        CapabilityUnavailableReason::Disabled => lang.text("비활성화됨", "Turned off"),
    }
}

pub fn collect_unavailable_capabilities(
    caps: Option<&Capabilities>,
    required: &[CapabilityId],
    lang: NaraDisplayLang,
) -> Vec<UnavailableCapabilityInfo> {
    let Some(caps) = caps else {
        return Vec::new();
    };
    required
        .iter()
        .filter_map(|&id| match caps.items.get(id.id()) {
            Some(CapabilityState::Unavailable { reason }) => Some(UnavailableCapabilityInfo {
                id,
                label: capability_label(id, lang),
                reason: *reason,
                reason_label: capability_reason(*reason, lang),
            }),
            _ => None,
        })
        .collect()
}

pub fn render_surface_capability_banner(
    palette: &'static ThemePalette,
    items: &[UnavailableCapabilityInfo],
    lang: NaraDisplayLang,
) -> Option<Div> {
    if items.is_empty() {
        return None;
    }
    let summary = items
        .iter()
        .map(|it| format!("{} ({})", it.label, it.reason_label))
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
                            .child(lang_format!(
                                lang,
                                "일부 서버 기능 제한: {summary}",
                                "Some server features are limited: {summary}"
                            )),
                    ),
            )
            .child(status_pill(
                palette,
                "▲",
                lang_format!(lang, "제한 {}건", "{} limited", items.len()),
                StatusTone::Needs,
            )),
    )
}

fn contains_korean(text: &str) -> bool {
    text.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c))
}

fn is_local_server_startup_diagnostic(lower: &str) -> bool {
    lower.contains("local nara server") || lower.contains("af-desk-server binary")
}

fn has_raw_tech_marker(lower: &str) -> bool {
    lower.starts_with("io error:")
        || lower.contains("transport error:")
        || lower.starts_with("websocket")
        || lower.starts_with("error sending request")
        || lower.contains("error sending request for url")
        || lower.contains("(os error ")
}

pub(crate) fn has_http_status_token(lower: &str, code: &str) -> bool {
    lower.match_indices(code).any(|(idx, _)| {
        let prev = lower[..idx].chars().next_back();
        let next = lower[idx + code.len()..].chars().next();
        let prev_ok =
            prev.is_none_or(|c| !c.is_ascii_alphanumeric() && !matches!(c, ':' | '.' | '_' | '-'));
        let next_ok =
            next.is_none_or(|c| !c.is_ascii_alphanumeric() && !matches!(c, '.' | '_' | '-'));
        prev_ok && next_ok
    })
}

pub(crate) fn classify_connection_error_ko(raw: &str) -> Option<&'static str> {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.contains("realtime disconnected") {
        return Some("실시간 연결이 끊겼습니다. 서버 상태를 확인한 뒤 다시 연결해 주세요.");
    }
    if lower.contains("heartbeat timeout") {
        return Some(
            "서버 응답이 없어 연결이 끊겼습니다. 서버 상태를 확인한 뒤 다시 연결해 주세요.",
        );
    }
    if lower.contains("connection refused")
        || lower.contains("os error 61")
        || lower.contains("econnrefused")
    {
        return Some(
            "서버가 응답하지 않아 연결이 거부됐습니다. 서버가 켜져 있는지 확인한 뒤 다시 연결해 주세요.",
        );
    }
    if lower.contains("address already in use") || lower.contains("os error 48") {
        return Some("사용 중인 로컬 포트입니다. 기존 연결을 정리하거나 다시 시도해 주세요.");
    }
    if lower.contains("instance mismatch") {
        return Some(
            "원격 서버 신원이 일치하지 않습니다. 연결 대상과 일회용 코드를 다시 확인해 주세요.",
        );
    }
    if lower.contains("connection reset")
        || lower.contains("broken pipe")
        || lower.contains("unexpected eof")
        || lower.contains("connection closed")
        || lower.contains("without closing handshake")
        || lower.contains("os error 54")
        || lower.contains("os error 32")
        || lower.contains("channel closed")
        || lower.contains("connection aborted")
    {
        return Some(
            "서버와의 연결이 예기치 않게 끊겼습니다. 서버 상태를 확인한 뒤 다시 연결해 주세요.",
        );
    }
    if lower.contains("timed out")
        || lower.contains("timeout")
        || lower.contains("os error 60")
        || lower.contains("etimedout")
    {
        return Some(
            "서버 응답 시간이 초과됐습니다. 네트워크와 서버 상태를 확인한 뒤 다시 시도해 주세요.",
        );
    }
    if has_http_status_token(&lower, "426")
        || lower.contains("version mismatch")
        || lower.contains("incompatible")
        || lower.contains("upgrade required")
    {
        return Some(
            "앱과 서버 버전이 맞지 않습니다. 앱이나 서버를 최신 버전으로 업데이트해 주세요.",
        );
    }
    if has_http_status_token(&lower, "401")
        || lower.contains("unauthorized")
        || lower.contains("revoked")
        || lower.contains("sign_in_required")
        || lower.contains("session_expired")
        || lower.contains("token_expired")
    {
        return Some("인증이 만료됐거나 거부됐습니다. 다시 로그인하거나 연결을 재설정해 주세요.");
    }
    if lower.contains("http error 403") || lower.contains("forbidden") {
        return Some("서버 접근 권한이 없습니다. 계정과 연결 설정을 확인해 주세요.");
    }
    if lower.contains("permission denied (publickey")
        || (lower.contains("permission denied") && lower.contains("publickey"))
    {
        return Some(
            "SSH 키 인증이 거부됐습니다. 포워드 전용 키 설정을 확인한 뒤 다시 시도해 주세요.",
        );
    }
    if lower.contains("host key verification failed") {
        return Some(
            "원격 호스트 키 확인에 실패했습니다. known_hosts 설정을 확인한 뒤 다시 시도해 주세요.",
        );
    }
    if lower.contains("ssh exited") || lower.contains("tunnel exited") {
        return Some(
            "원격 SSH 터널이 종료됐습니다. 네트워크와 원격 호스트 상태를 확인한 뒤 다시 붙기를 눌러 주세요.",
        );
    }
    if lower == "offline"
        || lower.contains("not connected to nara server")
        || lower.contains("not connected")
    {
        return Some("Nara 서버에 연결되지 않았습니다. 서버를 실행한 뒤 다시 연결해 주세요.");
    }
    if lower.contains("dns error")
        || lower.contains("failed to lookup")
        || lower.contains("name or service not known")
        || lower.contains("network is unreachable")
        || lower.contains("host is unreachable")
        || lower.contains("no route to host")
    {
        return Some(
            "서버 주소를 찾거나 네트워크에 닿을 수 없습니다. 주소와 네트워크 상태를 확인한 뒤 다시 시도해 주세요.",
        );
    }
    if lower.contains("http error 500")
        || lower.contains("http error 502")
        || lower.contains("http error 503")
        || lower.contains("http error 504")
        || lower.contains("bad gateway")
        || lower.contains("service unavailable")
    {
        return Some("서버가 일시적으로 요청을 처리하지 못했습니다. 잠시 뒤 다시 시도해 주세요.");
    }
    if has_raw_tech_marker(&lower) {
        return Some(
            "서버 연결에 문제가 생겼습니다. 서버 실행 상태를 확인한 뒤 다시 연결해 주세요.",
        );
    }
    None
}

fn format_with_optional_korean_prefix(trimmed: &str, fallback_to_generic: bool) -> String {
    let lower = trimmed.to_ascii_lowercase();
    if is_local_server_startup_diagnostic(&lower) {
        return trimmed.to_string();
    }
    if let Some((prefix, suffix)) = trimmed.split_once(": ") {
        let prefix_lower = prefix.to_ascii_lowercase();
        if contains_korean(prefix) && !has_raw_tech_marker(&prefix_lower) {
            if let Some(translated) = classify_connection_error_ko(suffix) {
                return format!("{prefix}: {translated}");
            }
            return trimmed.to_string();
        }
    }
    if let Some(translated) = classify_connection_error_ko(trimmed) {
        return translated.to_string();
    }
    if fallback_to_generic && !contains_korean(trimmed) {
        return "서버 연결에 문제가 생겼습니다. 서버 실행 상태를 확인한 뒤 다시 연결해 주세요."
            .to_string();
    }
    trimmed.to_string()
}

pub fn format_connection_error_ko(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "서버 연결 상태를 확인한 뒤 다시 연결해 주세요.".to_string();
    }
    format_with_optional_korean_prefix(trimmed, false)
}

pub fn format_disconnect_reason_ko(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "서버 연결 상태를 확인한 뒤 다시 연결해 주세요.".to_string();
    }
    format_with_optional_korean_prefix(trimmed, true)
}

pub fn disconnect_banner_detail(connection: &ConnectionHealth) -> String {
    connection
        .disconnect_reason
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(format_disconnect_reason_ko)
        .unwrap_or_else(|| "연결을 확인해 주세요.".to_string())
}

fn truncate_remote_width(raw: &str, max_units: usize) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "미지정".to_string();
    }
    let mut out = String::new();
    let mut used = 0usize;
    for ch in trimmed.chars() {
        let w = if ch.is_ascii() { 1 } else { 2 };
        if used + w > max_units {
            out.push('…');
            return out;
        }
        out.push(ch);
        used += w;
    }
    out
}

pub fn remote_attach_step_error_detail(msg: &str) -> String {
    let formatted = format_disconnect_reason_ko(msg);
    let concise = match formatted.split_once(": ") {
        Some((prefix, suffix)) if prefix.contains("단계(") && !suffix.trim().is_empty() => suffix,
        _ => formatted.as_str(),
    };
    truncate_remote_width(concise, 60)
}

#[cfg(test)]
mod tests {
    use desk_protocol::HostMode;

    use super::{
        disconnect_banner_detail, format_connection_error_ko, format_disconnect_header_line,
        format_disconnect_reason_ko, has_http_status_token, host_note, is_host_key_mismatch_error,
        remote_attach_step_error_detail,
    };
    use crate::surface_state::{ConnectionHealth, HostModeState};

    #[test]
    fn the_host_note_names_commands_that_exist_and_when_to_run_them() {
        let note = |mode| {
            host_note(&HostModeState {
                mode,
                ..Default::default()
            })
        };
        assert!(note(HostMode::Normal).is_none());
        assert!(note(HostMode::BootHold).expect("held").commands.is_empty());

        let moved = note(HostMode::Quarantine).expect("moved");
        assert_eq!(moved.commands, ["af-desk-host host adopt"]);
        let moved_detail = moved.detail.expect("detail");
        assert!(!moved_detail.contains("원래 컴퓨터를 없애고"));
        assert!(!moved_detail.contains("--original-retired"));
        assert!(moved_detail.contains("저장 공간과 모드 파일을 점검"));

        for uncertain_reason in [
            "",
            "data volume mount failed",
            "binding file missing",
            "empty machineId or empty lsblk SERIAL",
            "invalid or unreadable binding file",
            "host mode is unreadable (permission denied); treated as quarantine.",
            "Host is in quarantine; retire the original instance and run af-desk-host host adopt.",
            "volume mismatch check failed: permission denied",
            "no mismatch detected",
            "volume mismatch",
            "cloned volume detected",
            "저장 공간 불일치",
            "읽기 실패",
        ] {
            let unconfirmed = host_note(&HostModeState {
                mode: HostMode::Quarantine,
                reason: Some(uncertain_reason.to_string()),
                ..Default::default()
            })
            .expect("quarantine note");
            assert_eq!(unconfirmed.commands, ["af-desk-host host adopt"]);
            let detail = unconfirmed.detail.expect("detail");
            assert!(
                !detail.contains("원래 컴퓨터를 없애고"),
                "{uncertain_reason}: {detail}"
            );
            assert!(
                !detail.contains("--original-retired"),
                "{uncertain_reason}: {detail}"
            );
        }

        let confirmed = host_note(&HostModeState {
            mode: HostMode::Quarantine,
            reason: Some("binding mismatch".to_string()),
            ..Default::default()
        })
        .expect("confirmed mismatch note");
        assert_eq!(
            confirmed.commands,
            ["af-desk-host host adopt --original-retired <원래 컴퓨터 번호>"]
        );
        let detail = confirmed.detail.expect("detail");
        for part in [
            "원래 컴퓨터를 없애고",
            "GitHub 로그인과 Tailscale 연결도 끊으세요",
            "Nara 서버를 멈추고",
        ] {
            assert!(detail.contains(part), "{part}: {detail}");
        }

        let copied = note(HostMode::Adopting).expect("copied");
        assert_eq!(
            copied.commands,
            [
                "af hold --global --pause",
                "af-desk-host host adopt --commit"
            ]
        );
        assert!(
            copied
                .detail
                .expect("detail")
                .contains("Nara 서버를 멈춘 채로")
        );
    }

    #[test]
    fn a_folded_host_note_still_says_what_stays_stopped() {
        let mut host = HostModeState {
            mode: HostMode::BootHold,
            can_resume: true,
            folded: true,
            resume_error: Some("다시 시작하는 명령이 실패했어요.".into()),
            ..Default::default()
        };
        let folded = host_note(&host).expect("folded");
        assert_eq!(folded.title, "컴퓨터를 다시 켠 뒤 멈춰 있어요");
        assert_eq!(
            folded.detail.as_deref(),
            Some("새 작업, 봇, 예약은 시작하지 않아요.")
        );
        assert_eq!(
            folded.error.as_deref(),
            Some("다시 시작하는 명령이 실패했어요.")
        );

        host.resume_in_flight = true;
        assert_eq!(
            host_note(&host).expect("requested").title,
            "다시 시작을 요청했어요"
        );
    }

    #[test]
    fn format_connection_error_ko_maps_raw_transport_and_disconnect_errors_to_korean() {
        let cases = [
            ("IO error: Connection refused (os error 61)", "연결이 거부"),
            ("io error: Connection refused (os error 61)", "연결이 거부"),
            (
                "transport error: error sending request for url (http://127.0.0.1:4327/api/snapshot): tcp connect error: Connection refused (os error 61)",
                "연결이 거부",
            ),
            ("realtime disconnected", "실시간 연결이 끊겼습니다"),
            ("heartbeat timeout", "서버 응답이 없어"),
            ("realtime heartbeat timeout", "서버 응답이 없어"),
            (
                "WebSocket protocol error: Connection reset without closing handshake",
                "예기치 않게 끊겼습니다",
            ),
            ("Broken pipe (os error 32)", "예기치 않게 끊겼습니다"),
            ("operation timed out", "시간이 초과"),
            ("http error 401: unauthorized", "인증이 만료"),
            ("remote attach session revoked", "인증이 만료"),
            ("http error 403: forbidden", "접근 권한"),
            ("ssh exited with exit status: 255", "원격 SSH 터널"),
            ("Not connected to Nara server", "Nara 서버에 연결되지"),
            ("offline", "Nara 서버에 연결되지"),
            (
                "dns error: failed to lookup address information",
                "서버 주소를 찾거나",
            ),
            (
                "http error 503: service unavailable",
                "일시적으로 요청을 처리",
            ),
            (
                "IO error: 알 수 없는 오류 (os error 99)",
                "서버 연결에 문제가 생겼습니다",
            ),
            ("   ", "서버 연결 상태를 확인한 뒤"),
        ];

        for (raw, expected) in cases {
            let formatted = format_connection_error_ko(raw);
            assert!(
                formatted.contains(expected),
                "raw={raw:?} -> formatted={formatted:?} missing {expected:?}"
            );
            for forbidden in [
                "IO error",
                "io error",
                "Connection refused",
                "os error",
                "realtime disconnected",
                "heartbeat timeout",
                "transport error",
                "Not connected to Nara server",
            ] {
                assert!(
                    !formatted.contains(forbidden),
                    "raw={raw:?} leaked raw fragment {forbidden:?} in {formatted:?}"
                );
            }
            assert_eq!(
                format_connection_error_ko(&formatted),
                formatted,
                "formatter must be idempotent for {raw:?}"
            );
        }

        let generic_disconnect = format_disconnect_reason_ko("unexpected websocket failure");
        assert!(generic_disconnect.contains("서버 연결에 문제가 생겼습니다"));
        assert_eq!(
            format_disconnect_reason_ko(&generic_disconnect),
            generic_disconnect
        );
    }

    #[test]
    fn format_connection_error_ko_preserves_non_transport_and_korean_messages() {
        let preserved = [
            "SSH 포워드 응답 지연",
            "매우긴원격터널종료사유-네트워크인터페이스변경및재협상시간초과-확인필요",
            "서버와 연결이 끊어졌습니다.",
            "https://desk.internal.example.com/api/events/stream 연결이 끊어져 프로젝트 목록 동기화를 다시 시도하는 중입니다.",
            "연결이 끊겨 새 작업을 시작할 수 없습니다.",
            "로컬 브라우저 열기: 원격 VM 모드에서 비활성 (로컬 전용)",
            "포트 4327 포워드 연결이 거부되었습니다.",
            "Select Claude or Codex instead",
            "Session f401a not found",
            "http error 409: Change reply style separately.",
            "http error 404: Session f401a not found",
            "timed out after 20s waiting for local Nara server in /tmp (log: /tmp/desk.log)",
            "local Nara server exited early (exit status: 1) before becoming ready (log: /tmp/desk.log) (Connection refused)",
            "could not locate af-desk-server binary (checked ../Resources/bin/af-desk-server); build with `cargo build --release`",
        ];
        for msg in preserved {
            assert_eq!(format_connection_error_ko(msg), msg);
        }

        assert!(!has_http_status_token("session f401a not found", "401"));
        assert!(!has_http_status_token("run-401-id", "401"));
        assert!(!has_http_status_token(
            "connect failed on 127.0.0.1:4010",
            "401"
        ));
        assert!(has_http_status_token("http error 401: unauthorized", "401"));
        assert!(has_http_status_token("status (401)", "401"));
    }

    #[test]
    fn mixed_korean_and_remote_attach_errors_preserve_stage_prefix_and_translate_suffix() {
        let mismatch = format_connection_error_ko(
            "4단계(서버 신원 확인) 실패: remote server instance mismatch: expected 'a', got 'b'",
        );
        assert!(mismatch.starts_with("4단계(서버 신원 확인) 실패: "));
        assert!(mismatch.contains("원격 서버 신원이 일치하지 않습니다"));
        assert!(!mismatch.contains("instance mismatch"));
        assert_eq!(format_connection_error_ko(&mismatch), mismatch);

        let refused = format_connection_error_ko(
            "3단계(SSH 포워드 및 헬스 확인) 실패 — 로컬 서버를 대신 띄우지 않았습니다: IO error: Connection refused (os error 61)",
        );
        assert!(refused.starts_with(
            "3단계(SSH 포워드 및 헬스 확인) 실패 — 로컬 서버를 대신 띄우지 않았습니다: "
        ));
        assert!(refused.contains("연결이 거부"));
        assert!(!refused.contains("Connection refused"));

        let addr_in_use = format_connection_error_ko(
            "3단계(SSH 포워드 및 헬스 확인) 실패: bind Address already in use",
        );
        assert!(addr_in_use.starts_with("3단계(SSH 포워드 및 헬스 확인) 실패: "));
        assert!(addr_in_use.contains("사용 중인 로컬 포트"));
        assert!(!addr_in_use.contains("Address already in use"));

        let remote_ssh = remote_attach_step_error_detail("ssh exited with exit status: 255");
        assert!(remote_ssh.contains("원격 SSH 터널"));
        assert!(!remote_ssh.contains("ssh exited"));

        let pubkey_raw = "2단계(일회용 코드 발급) 실패 — 로컬 서버를 대신 띄우지 않았습니다: ssh session issue failed (exit Some(255)): Permission denied (publickey).";
        let pubkey_disconnect = format_disconnect_reason_ko(pubkey_raw);
        assert!(pubkey_disconnect.contains("SSH 키 인증이 거부됐습니다"));
        assert!(!pubkey_disconnect.contains("서버 연결에 문제가 생겼습니다"));
        let pubkey_card = remote_attach_step_error_detail(pubkey_raw);
        assert!(pubkey_card.starts_with("SSH 키 인증이 거부됐습니다"));
        assert!(!pubkey_card.contains("2단계("));

        let host_key_raw = "2단계(일회용 코드 발급) 실패 — 로컬 서버를 대신 띄우지 않았습니다: Host key verification failed.";
        let host_key_card = remote_attach_step_error_detail(host_key_raw);
        assert!(host_key_card.starts_with("원격 호스트 키 확인에 실패"));
        assert!(is_host_key_mismatch_error(host_key_raw));
        assert!(is_host_key_mismatch_error(&host_key_card));
        assert!(!is_host_key_mismatch_error(
            "3단계(SSH 포워드 및 헬스 확인) 실패: IO error: Connection refused (os error 61)"
        ));

        let unknown_stage_raw = "2단계(일회용 코드 발급) 실패 — 로컬 서버를 대신 띄우지 않았습니다: custom remote helper exited with code 9";
        assert_eq!(
            format_disconnect_reason_ko(unknown_stage_raw),
            unknown_stage_raw
        );

        let remote_korean =
            remote_attach_step_error_detail("포트 4327 포워드 연결이 거부되었습니다.");
        assert_eq!(remote_korean, "포트 4327 포워드 연결이 거부되었습니다.");
    }

    #[test]
    fn disconnect_banner_detail_formats_raw_reasons_to_korean() {
        let mut conn = ConnectionHealth {
            connected: false,
            last_connected_at_hms: "12:00:00".to_string(),
            disconnect_reason: Some("realtime disconnected".to_string()),
            ..Default::default()
        };
        let detail = disconnect_banner_detail(&conn);
        assert!(detail.contains("실시간 연결이 끊겼습니다"));
        assert!(!detail.contains("realtime disconnected"));
        let line = format_disconnect_header_line(&conn).expect("single line header");
        assert!(line.contains("연결이 끊겼어요 · 12:00까지 받음"));
        assert!(!line.contains('\n'));

        conn.disconnect_reason = Some("IO error: Connection refused (os error 61)".to_string());
        let refused = disconnect_banner_detail(&conn);
        assert!(refused.contains("연결이 거부"));
        assert!(!refused.contains("IO error"));
        assert!(!refused.contains("os error 61"));

        conn.disconnect_reason = Some("SSH 포워드 응답 지연".to_string());
        assert_eq!(disconnect_banner_detail(&conn), "SSH 포워드 응답 지연");

        conn.disconnect_reason = None;
        assert_eq!(disconnect_banner_detail(&conn), "연결을 확인해 주세요.");
    }

    #[test]
    fn actionable_connection_error_classifies_auth_identity_and_startup_failures() {
        for raw in [
            "HTTP error 401 unauthorized",
            "HTTP error 403 forbidden",
            "HTTP error 426 upgrade required",
            "bind Address already in use (os error 48)",
            "session_expired",
            "token_expired",
            "incompatible protocol",
            "instance mismatch with remote host",
            "version mismatch",
            "Host key verification failed.",
            "Permission denied (publickey).",
            "local nara server failed to start (log: /tmp/nara.log)",
            "af-desk-server binary not found",
            "AFDESK_SERVER_BIN is not an executable file",
            "orphaned Nara server pid 1234 refused to exit during recovery",
            "인증이 만료됐습니다",
            "서버 접근 권한이 없습니다",
            "로그: /tmp/nara.log",
            "로그 경로를 확인해 주세요",
            "앱을 다시 설치해 주세요",
            "카탈로그를 불러오지 못했습니다",
        ] {
            assert!(
                super::is_actionable_connection_error(raw),
                "expected actionable: {raw}"
            );
        }
        assert!(format_connection_error_ko("version mismatch").contains("버전"));
        assert!(format_connection_error_ko("HTTP error 426 upgrade required").contains("버전"));
        assert!(format_connection_error_ko("session_expired").contains("인증"));
        assert!(format_connection_error_ko("token_expired").contains("인증"));
        for raw in [
            "",
            "realtime disconnected",
            "heartbeat timeout",
            "IO error: Connection refused (os error 61)",
            "connection reset by peer",
            "not connected to nara server",
            "실시간 연결이 끊겼습니다. 서버 상태를 확인한 뒤 다시 연결해 주세요.",
            "서버 연결에 문제가 생겼습니다. 서버 실행 상태를 확인한 뒤 다시 연결해 주세요.",
            "서버 주소를 찾거나 네트워크에 닿을 수 없습니다. 주소와 네트워크 상태를 확인한 뒤 다시 시도해 주세요.",
            "transport error: error sending request for url (http://127.0.0.1:4327/health)",
        ] {
            assert!(
                !super::is_actionable_connection_error(raw),
                "expected plain disconnect: {raw}"
            );
        }
    }
}
