use desk_protocol::{CompletionCheckItem, CompletionCheckTone, SessionCheckUsageSummary};
use gpui::{Div, FontWeight, ParentElement, Styled, div, prelude::*, px, rgb, rgba};
use serde_json::Value;

use crate::theme::{
    MONO_FONT_FAMILY, StatusTone, ThemePalette, radius, space, status_pill, type_scale,
};
use crate::ui_components::nara::NaraDisplayLang;

const MAX_DISPLAY_TEXT_CHARS: usize = 280;

fn truncate_chars_ellipsis(input: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    if input.chars().nth(max_chars).is_none() {
        return input.to_string();
    }
    let end = input
        .char_indices()
        .nth(max_chars - 1)
        .map_or(input.len(), |(idx, _)| idx);
    format!("{}…", &input[..end])
}

pub fn sanitize_display_text(raw: &str, max_chars: usize) -> String {
    let flattened = raw
        .chars()
        .map(|ch| {
            if matches!(ch, '\n' | '\r' | '\t') {
                ' '
            } else {
                ch
            }
        })
        .collect::<String>();
    let masked = crate::thread_pane::login_again::mask_secrets(&flattened);
    let collapsed = masked.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return String::new();
    }
    let sanitized = desk_protocol::mcp::sanitize_mcp_error_message(&collapsed);
    truncate_chars_ellipsis(&sanitized, max_chars)
}

pub fn from_item(value: &Value) -> Option<CompletionCheckItem> {
    CompletionCheckItem::from_value(value)
}

pub fn title(item: &CompletionCheckItem, lang: NaraDisplayLang) -> &'static str {
    match item.tone() {
        CompletionCheckTone::Passed => lang.text("검사 명령 통과", "Check commands passed"),
        CompletionCheckTone::Failed => lang.text("검사 실패", "Checks failed"),
        CompletionCheckTone::Active => match item.state.as_deref() {
            Some("check_pending") => lang.text("검사 대기 중", "Check pending"),
            Some("check_running") => lang.text("검사 실행 중", "Running checks"),
            Some("retry_queued") => lang.text("자동 수정 대기 중", "Auto-fix queued"),
            Some("retry_running") => lang.text("자동 수정 실행 중", "Running auto-fix"),
            _ => lang.text("실행하지 못함", "Could not run"),
        },
        CompletionCheckTone::NotRun => lang.text("실행하지 못함", "Could not run"),
    }
}

pub fn behavior_label(item: &CompletionCheckItem, lang: NaraDisplayLang) -> Option<&'static str> {
    if item.state.as_deref() != Some("reported") {
        return None;
    }
    Some(match item.behavior_check.as_deref() {
        Some("confirmed") => lang.text("동작 확인", "Behavior confirmed"),
        _ => lang.text("동작 확인 안 됨", "Behavior not confirmed"),
    })
}

pub fn status_badge_spec(
    item: &CompletionCheckItem,
    lang: NaraDisplayLang,
) -> (&'static str, &'static str, StatusTone) {
    match item.tone() {
        CompletionCheckTone::Passed => ("✓", lang.text("통과", "Passed"), StatusTone::Done),
        CompletionCheckTone::Failed => ("!", lang.text("실패", "Failed"), StatusTone::Failed),
        CompletionCheckTone::Active => ("•", lang.text("진행 중", "Running"), StatusTone::Running),
        CompletionCheckTone::NotRun => ("–", lang.text("미실행", "Not run"), StatusTone::Idle),
    }
}

fn reason_label(reason: &str, lang: NaraDisplayLang) -> Option<&'static str> {
    match reason {
        "limit_reached" => {
            Some(lang.text("자동 반환 한도에 도달했어요", "Auto-return limit reached"))
        }
        "no_progress" => Some(lang.text(
            "코드와 실패가 같아 일찍 멈췄어요",
            "Stopped early due to no progress",
        )),
        "retry_unavailable" => {
            Some(lang.text("자동 수정 턴을 열 수 없어요", "Auto-retry unavailable"))
        }
        "stopped" => Some(lang.text("검사가 중단됐어요", "Check was stopped")),
        "interrupted" => Some(lang.text("검사가 끊어졌어요", "Check was interrupted")),
        "approval_required" => Some(lang.text("명령 승인이 필요해요", "Command approval required")),
        "remote_host" => Some(lang.text(
            "원격 호스트에서는 실행하지 않아요",
            "Not run on remote host",
        )),
        "check_error" => Some(lang.text(
            "검사 실행 중 오류가 발생했어요",
            "Error while running check",
        )),
        _ => None,
    }
}

fn stopped_by_label(stopped_by: &str, lang: NaraDisplayLang) -> Option<&'static str> {
    match stopped_by {
        "user_message" => Some(lang.text("사용자 메시지", "User message")),
        "cancel" => Some(lang.text("취소", "Cancelled")),
        "estop" => Some(lang.text("비상 정지", "Emergency stop")),
        "project_paused" => Some(lang.text("프로젝트 일시 정지", "Project paused")),
        "provider_disabled" => Some(lang.text("프로바이더 비활성", "Provider disabled")),
        "usage_limit" => Some(lang.text("사용량 한도", "Usage limit")),
        "policy_denied" => Some(lang.text("정책 거부", "Policy denied")),
        "approval_changed" => Some(lang.text("승인 변경", "Approval changed")),
        "feature_disabled" => Some(lang.text("기능 꺼짐", "Feature disabled")),
        _ => None,
    }
}

pub fn reason_text(item: &CompletionCheckItem, lang: NaraDisplayLang) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(reason) = item.reason.as_deref() {
        let label = match reason_label(reason, lang) {
            Some(known) => known.to_string(),
            None => {
                let safe = sanitize_display_text(reason, MAX_DISPLAY_TEXT_CHARS);
                match lang {
                    NaraDisplayLang::Ko => format!("사유 확인 불가 ({safe})"),
                    NaraDisplayLang::En => format!("Unknown reason ({safe})"),
                }
            }
        };
        parts.push(label);
    }
    if let Some(stopped_by) = item.stopped_by.as_deref() {
        let label = match stopped_by_label(stopped_by, lang) {
            Some(known) => known.to_string(),
            None => {
                let safe = sanitize_display_text(stopped_by, MAX_DISPLAY_TEXT_CHARS);
                match lang {
                    NaraDisplayLang::Ko => format!("중단 사유 확인 불가 ({safe})"),
                    NaraDisplayLang::En => format!("Unknown stop ({safe})"),
                }
            }
        };
        parts.push(label);
    }
    if let Some(detail) = item.stop_detail.as_deref() {
        let safe = sanitize_display_text(detail, MAX_DISPLAY_TEXT_CHARS);
        if !safe.is_empty() {
            parts.push(safe);
        }
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

pub fn web_approval_hint(
    item: &CompletionCheckItem,
    lang: NaraDisplayLang,
) -> Option<&'static str> {
    (item.reason.as_deref() == Some("approval_required")).then_some(lang.text(
        "명령 승인은 웹 프로젝트 설정에서만 할 수 있어요.",
        "Command approval is available in Web project settings only.",
    ))
}

pub fn returns_summary(item: &CompletionCheckItem, lang: NaraDisplayLang) -> String {
    match lang {
        NaraDisplayLang::Ko => format!(
            "자동 반환 {}/{}회 · 자동 턴 {}회",
            item.returned_count,
            item.max_returns,
            item.auto_turn_ids.len()
        ),
        NaraDisplayLang::En => format!(
            "Auto-returns {}/{} · Auto-turns {}",
            item.returned_count,
            item.max_returns,
            item.auto_turn_ids.len()
        ),
    }
}

fn format_with_commas(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (idx, ch) in digits.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out.chars().rev().collect()
}

pub fn usage_text(
    item: &CompletionCheckItem,
    usage: Option<&SessionCheckUsageSummary>,
    lang: NaraDisplayLang,
) -> Option<String> {
    if item.auto_turn_ids.is_empty() {
        return None;
    }
    let unknown_line = || {
        lang.text(
            "이 대화의 자동 턴 전체 사용량: 모름",
            "Auto-turn usage (whole session): Unknown",
        )
        .to_string()
    };
    let Some(usage) = usage else {
        return Some(unknown_line());
    };
    match usage.usage_status.as_str() {
        "observed" => {
            let Some(raw_tokens) = usage.total_tokens else {
                return Some(unknown_line());
            };
            let tokens = format_with_commas(raw_tokens);
            Some(match lang {
                NaraDisplayLang::Ko => format!("이 대화의 자동 턴 전체 사용량: {tokens} tok"),
                NaraDisplayLang::En => format!("Auto-turn usage (whole session): {tokens} tok"),
            })
        }
        "partial" => match usage.total_tokens {
            Some(raw_tokens) => {
                let tokens = format_with_commas(raw_tokens);
                Some(match lang {
                    NaraDisplayLang::Ko => format!(
                        "이 대화의 자동 턴 전체 사용량: {tokens} tok (일부 모름 · {}턴 미집계)",
                        usage.unknown_turns
                    ),
                    NaraDisplayLang::En => format!(
                        "Auto-turn usage (whole session): {tokens} tok (partial · {} unknown)",
                        usage.unknown_turns
                    ),
                })
            }
            None => Some(match lang {
                NaraDisplayLang::Ko => format!(
                    "이 대화의 자동 턴 전체 사용량: 일부 모름 · {}턴 미집계",
                    usage.unknown_turns
                ),
                NaraDisplayLang::En => format!(
                    "Auto-turn usage (whole session): partial · {} unknown",
                    usage.unknown_turns
                ),
            }),
        },
        _ => Some(unknown_line()),
    }
}

pub fn plain_text(item: &CompletionCheckItem, lang: NaraDisplayLang) -> String {
    let mut lines = vec![format!(
        "{} — {}",
        title(item, lang),
        returns_summary(item, lang)
    )];
    if let Some(behavior) = behavior_label(item, lang) {
        lines.push(behavior.to_string());
    }
    if let Some(reason) = reason_text(item, lang) {
        lines.push(reason);
    }
    if let Some(hint) = web_approval_hint(item, lang) {
        lines.push(hint.to_string());
    }
    for failure in &item.failures {
        let outcome = if failure.timed_out {
            lang.text("시간 초과", "Timed out").to_string()
        } else if let Some(code) = failure.exit_code {
            format!("exit {code}")
        } else {
            lang.text("실패", "Failed").to_string()
        };
        lines.push(format!(
            "- {} ({outcome})",
            sanitize_display_text(&failure.command, MAX_DISPLAY_TEXT_CHARS)
        ));
    }
    lines.join("\n")
}

pub fn render_card(
    item: &CompletionCheckItem,
    usage: Option<&SessionCheckUsageSummary>,
    lang: NaraDisplayLang,
    palette: &ThemePalette,
) -> Div {
    let (glyph, badge, tone) = status_badge_spec(item, lang);
    let behavior = behavior_label(item, lang);
    let reason = reason_text(item, lang);
    let approval_hint = web_approval_hint(item, lang);
    let usage_line = usage_text(item, usage, lang);

    div()
        .w_full()
        .p(px(space::S4U))
        .rounded(px(radius::XL))
        .bg(rgb(palette.s1))
        .border_1()
        .border_color(rgba(palette.line))
        .flex()
        .flex_col()
        .gap(px(space::S2_5U))
        .child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(space::S2U))
                        .child(
                            div()
                                .whitespace_nowrap()
                                .text_size(px(type_scale::TITLE))
                                .line_height(px(type_scale::LH_TITLE))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg))
                                .child(title(item, lang)),
                        )
                        .child(status_pill(palette, glyph, badge, tone)),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(rgb(palette.fg3))
                        .child(returns_summary(item, lang)),
                ),
        )
        .when_some(behavior, |card, label| {
            card.child(
                div()
                    .w_full()
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .text_color(rgb(palette.fg2))
                    .child(label),
            )
        })
        .when_some(reason, |card, text| {
            card.child(
                div()
                    .w_full()
                    .text_size(px(type_scale::UI))
                    .line_height(px(type_scale::LH_UI))
                    .text_color(rgb(palette.fg2))
                    .child(text),
            )
        })
        .when_some(approval_hint, |card, hint| {
            card.child(
                div()
                    .w_full()
                    .rounded(px(radius::SM))
                    .bg(rgb(palette.s2))
                    .px(px(space::S2_5U))
                    .py(px(space::S1_5U))
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .text_color(rgb(palette.fg2))
                    .child(hint),
            )
        })
        .when(!item.failures.is_empty(), |card| {
            card.child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(space::S1_5U))
                    .children(item.failures.iter().map(|failure| {
                        let outcome = if failure.timed_out {
                            lang.text("시간 초과", "Timed out").to_string()
                        } else if let Some(code) = failure.exit_code {
                            format!("exit {code}")
                        } else {
                            lang.text("실패", "Failed").to_string()
                        };
                        div()
                            .w_full()
                            .rounded(px(radius::SM))
                            .bg(rgb(palette.s2))
                            .px(px(space::S2_5U))
                            .py(px(space::S1_5U))
                            .flex()
                            .flex_wrap()
                            .items_baseline()
                            .justify_between()
                            .gap(px(space::S2U))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .font_family(MONO_FONT_FAMILY)
                                    .text_size(px(type_scale::XS2))
                                    .line_height(px(type_scale::LH_XS2))
                                    .text_color(rgb(palette.fg))
                                    .child(sanitize_display_text(
                                        &failure.command,
                                        MAX_DISPLAY_TEXT_CHARS,
                                    )),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .text_size(px(type_scale::XS2))
                                    .line_height(px(type_scale::LH_XS2))
                                    .text_color(rgb(palette.failed))
                                    .child(outcome),
                            )
                    })),
            )
        })
        .when_some(usage_line, |card, text| {
            card.child(
                div()
                    .w_full()
                    .border_t_1()
                    .border_color(rgba(palette.line))
                    .pt(px(space::S2U))
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .text_color(rgb(palette.fg3))
                    .child(text),
            )
        })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn passed_failed_not_run_and_approval_hint_localize_for_ko_and_en() {
        let passed = from_item(&json!({
            "kind": "completion_check",
            "chainId": "cc-p",
            "state": "reported",
            "status": "passed",
            "returnedCount": 0,
            "maxReturns": 3,
            "autoTurnIds": []
        }))
        .expect("passed");
        assert_eq!(title(&passed, NaraDisplayLang::Ko), "검사 명령 통과");
        assert_eq!(title(&passed, NaraDisplayLang::En), "Check commands passed");
        for (state, behavior_check, expected) in [
            ("reported", None, Some("동작 확인 안 됨")),
            ("reported", Some("agent_said_so"), Some("동작 확인 안 됨")),
            ("reported", Some("confirmed"), Some("동작 확인")),
            ("check_running", Some("confirmed"), None),
        ] {
            let item = from_item(&json!({
                "kind": "completion_check",
                "chainId": "cc-b",
                "state": state,
                "behaviorCheck": behavior_check
            }))
            .expect("behavior");
            assert_eq!(behavior_label(&item, NaraDisplayLang::Ko), expected);
        }
        assert_eq!(usage_text(&passed, None, NaraDisplayLang::Ko), None);

        let failed = from_item(&json!({
            "kind": "completion_check",
            "chainId": "cc-f",
            "state": "reported",
            "status": "failed",
            "reason": "limit_reached",
            "returnedCount": 3,
            "maxReturns": 3,
            "failures": [{ "index": 0, "command": "cargo test", "exitCode": 101 }],
            "autoTurnIds": ["t-2", "t-3", "t-4"]
        }))
        .expect("failed");
        assert_eq!(title(&failed, NaraDisplayLang::Ko), "검사 실패");
        assert_eq!(title(&failed, NaraDisplayLang::En), "Checks failed");
        assert_eq!(
            reason_text(&failed, NaraDisplayLang::En).as_deref(),
            Some("Auto-return limit reached")
        );
        let observed = SessionCheckUsageSummary {
            turns: 3,
            unknown_turns: 0,
            usage_status: "observed".to_string(),
            total_tokens: Some(12345),
        };
        assert_eq!(
            usage_text(&failed, Some(&observed), NaraDisplayLang::Ko).as_deref(),
            Some("이 대화의 자동 턴 전체 사용량: 12,345 tok")
        );
        assert_eq!(
            usage_text(&failed, Some(&observed), NaraDisplayLang::En).as_deref(),
            Some("Auto-turn usage (whole session): 12,345 tok")
        );
        let zero_observed = SessionCheckUsageSummary {
            turns: 1,
            unknown_turns: 0,
            usage_status: "observed".to_string(),
            total_tokens: Some(0),
        };
        assert_eq!(
            usage_text(&failed, Some(&zero_observed), NaraDisplayLang::En).as_deref(),
            Some("Auto-turn usage (whole session): 0 tok")
        );
        let missing_observed = SessionCheckUsageSummary {
            turns: 1,
            unknown_turns: 0,
            usage_status: "observed".to_string(),
            total_tokens: None,
        };
        assert_eq!(
            usage_text(&failed, Some(&missing_observed), NaraDisplayLang::En).as_deref(),
            Some("Auto-turn usage (whole session): Unknown")
        );
        let partial = SessionCheckUsageSummary {
            turns: 3,
            unknown_turns: 1,
            usage_status: "partial".to_string(),
            total_tokens: Some(800),
        };
        assert_eq!(
            usage_text(&failed, Some(&partial), NaraDisplayLang::En).as_deref(),
            Some("Auto-turn usage (whole session): 800 tok (partial · 1 unknown)")
        );
        let partial_no_total = SessionCheckUsageSummary {
            turns: 3,
            unknown_turns: 1,
            usage_status: "partial".to_string(),
            total_tokens: None,
        };
        assert_eq!(
            usage_text(&failed, Some(&partial_no_total), NaraDisplayLang::Ko).as_deref(),
            Some("이 대화의 자동 턴 전체 사용량: 일부 모름 · 1턴 미집계")
        );
        assert_eq!(
            usage_text(&failed, Some(&partial_no_total), NaraDisplayLang::En).as_deref(),
            Some("Auto-turn usage (whole session): partial · 1 unknown")
        );
        assert_eq!(
            usage_text(&failed, None, NaraDisplayLang::Ko).as_deref(),
            Some("이 대화의 자동 턴 전체 사용량: 모름")
        );

        let approval = from_item(&json!({
            "kind": "completion_check",
            "chainId": "cc-a",
            "state": "reported",
            "status": "not_run",
            "reason": "approval_required",
            "autoTurnIds": []
        }))
        .expect("approval_required");
        assert_eq!(title(&approval, NaraDisplayLang::Ko), "실행하지 못함");
        assert_eq!(title(&approval, NaraDisplayLang::En), "Could not run");
        assert_eq!(
            web_approval_hint(&approval, NaraDisplayLang::Ko),
            Some("명령 승인은 웹 프로젝트 설정에서만 할 수 있어요.")
        );
        assert_eq!(
            web_approval_hint(&approval, NaraDisplayLang::En),
            Some("Command approval is available in Web project settings only.")
        );
    }

    #[test]
    fn sanitize_display_text_redacts_secrets_flattens_newlines_and_caps_length() {
        let cmd = "curl\n--password hunter2\t--token tok_abc --api-key key_xyz --secret top_secret\n-H \"Authorization: Bearer jwt_secret_999\" https://u:p@example.com/hook?api_key=qsecret";
        let sanitized = sanitize_display_text(cmd, MAX_DISPLAY_TEXT_CHARS);
        assert!(!sanitized.contains('\n'));
        assert!(!sanitized.contains('\t'));
        for secret in [
            "hunter2",
            "tok_abc",
            "key_xyz",
            "top_secret",
            "jwt_secret_999",
            "u:p@",
            "qsecret",
        ] {
            assert!(
                !sanitized.contains(secret),
                "{secret} leaked in {sanitized}"
            );
        }
        assert!(sanitized.contains("[REDACTED]"));

        let cases = [
            (
                "curl -H \"Authorization: token shortTok\"",
                &["shortTok"][..],
            ),
            ("curl -H \"Authorization:Bearer LEAK2\"", &["LEAK2"][..]),
            ("PASSWORD=\"LEAK3a LEAK3b\" run", &["LEAK3a", "LEAK3b"][..]),
            (
                "cli --password=\"alpha bravo charlie\" --ok yes",
                &["alpha", "bravo", "charlie"][..],
            ),
            ("curl -H \"X-Api-Key: LEAK1\"", &["LEAK1"][..]),
            ("curl -H \"PRIVATE-TOKEN: LEAK7\"", &["LEAK7"][..]),
            ("curl -H \"Cookie: sid=LEAK5; a=b\"", &["LEAK5", "a=b"][..]),
            ("cli --passwd hunter2", &["hunter2"][..]),
            ("cli --credential secret1", &["secret1"][..]),
            ("cli --access-key ak1", &["ak1"][..]),
            ("cli --access-key=ak2", &["ak2"][..]),
            ("cli --private-key pk1", &["pk1"][..]),
            ("cli --private-key=pk2", &["pk2"][..]),
            ("cli --auth tok1", &["tok1"][..]),
            ("cli -auth tok2", &["tok2"][..]),
            ("auth=tok3 run", &["tok3"][..]),
            ("cli auth: tok4", &["tok4"][..]),
            ("cli --password\nsecretLine", &["secretLine"][..]),
        ];
        for (raw, secrets) in cases {
            let out = sanitize_display_text(raw, MAX_DISPLAY_TEXT_CHARS);
            for secret in secrets {
                assert!(!out.contains(secret), "{secret} leaked from {raw} -> {out}");
            }
            assert!(
                out.contains("[REDACTED]"),
                "missing mask for {raw} -> {out}"
            );
        }

        let safe_cli = sanitize_display_text(
            "git log --author kim && srv --no-auth --port 80",
            MAX_DISPLAY_TEXT_CHARS,
        );
        assert_eq!(safe_cli, "git log --author kim && srv --no-auth --port 80");

        let exact_280 = "a".repeat(MAX_DISPLAY_TEXT_CHARS);
        let kept = sanitize_display_text(&exact_280, MAX_DISPLAY_TEXT_CHARS);
        assert_eq!(kept, exact_280);
        assert_eq!(kept.chars().count(), MAX_DISPLAY_TEXT_CHARS);

        let long_raw = format!("run {}", "a".repeat(400));
        let truncated = sanitize_display_text(&long_raw, MAX_DISPLAY_TEXT_CHARS);
        assert!(truncated.ends_with('…'));
        assert_eq!(truncated.chars().count(), MAX_DISPLAY_TEXT_CHARS);

        let item = from_item(&json!({
            "kind": "completion_check",
            "chainId": "cc-sec",
            "state": "reported",
            "status": "failed",
            "reason": "custom_reason\n--token leak_reason",
            "stopDetail": "detail\n--secret leak_detail",
            "failures": [
                { "index": 0, "command": format!("deploy --password leak_cmd\n{}", "x".repeat(350)), "exitCode": 1 }
            ]
        }))
        .expect("secret item");
        let reason = reason_text(&item, NaraDisplayLang::En).expect("reason");
        let text = plain_text(&item, NaraDisplayLang::En);
        assert!(!reason.contains("leak_reason"));
        assert!(!reason.contains("leak_detail"));
        assert!(!reason.contains('\n'));
        assert!(!text.contains("leak_cmd"));
        assert!(!text.contains("leak_reason"));
        assert!(!text.contains("leak_detail"));
        assert!(text.contains('…'));
    }
}
