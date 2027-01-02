use std::rc::Rc;
use std::sync::Arc;

pub(crate) use desk_protocol::workflows::is_workflow_run_active;
use desk_protocol::workflows::{
    format_handoff_goal_summary, format_step_trace_line, is_handoff_pending,
};
use desk_protocol::{
    WorkflowDryRunResponse, WorkflowRunStepsResponse, WorkflowTrialEffect, WorkflowTrialRecord,
    WorkflowTrialToolCatalog,
};
use gpui::prelude::FluentBuilder;
use gpui::{
    Div, FontWeight, InteractiveElement, ParentElement, StatefulInteractiveElement, Styled, div,
    px, rgb, rgba,
};

use crate::theme::{
    StatusTone, ThemePalette, border, danger_pill_colors, radius, space, status_pill, type_scale,
};

fn card(p: &'static ThemePalette, pad: f32, gap: f32) -> Div {
    div()
        .p(px(pad))
        .rounded(px(radius::SM))
        .bg(rgb(p.bg))
        .border(px(border::HAIRLINE))
        .border_color(rgba(p.line2))
        .flex()
        .flex_col()
        .gap(px(gap))
}

fn mono(text: String, color: u32) -> Div {
    div()
        .font_family(type_scale::FONT_MONO)
        .text_size(px(type_scale::XS3))
        .text_color(rgb(color))
        .child(text)
}

pub(crate) fn display_state_badge(state: &str) -> (&'static str, &'static str, StatusTone) {
    match state.trim().to_ascii_lowercase().as_str() {
        "succeeded" | "completed" | "done" => ("✓", "완료", StatusTone::Done),
        "failed" | "error" => ("!", "실패", StatusTone::Failed),
        "running" | "in_progress" => ("●", "실행 중", StatusTone::Running),
        "awaiting_approval" | "waiting" => ("◉", "승인 대기", StatusTone::Needs),
        "skipped" => ("–", "건너뜀", StatusTone::Idle),
        "cancelled" | "canceled" => ("×", "취소됨", StatusTone::Idle),
        "not_run" | "pending" | "" => ("○", "미실행", StatusTone::Idle),
        _ => ("○", "대기", StatusTone::Idle),
    }
}

pub(crate) fn trial_receipt_badge(status: &str) -> (&'static str, &'static str, StatusTone) {
    match status.trim().to_ascii_lowercase().as_str() {
        "valid" => ("✓", "시범 검증됨", StatusTone::Done),
        "stale" => ("!", "정의 변경됨 · 재시범 필요", StatusTone::Needs),
        "expired" => ("!", "시범 만료됨", StatusTone::Failed),
        _ => ("○", "미검증", StatusTone::Idle),
    }
}

pub(crate) fn trial_primary_action_label(trial: Option<&WorkflowTrialRecord>) -> &'static str {
    let Some(t) = trial else {
        return "시범 실행";
    };
    match t.status.trim().to_ascii_lowercase().as_str() {
        "draft" | "awaiting_confirm" | "created" => "확정 실행",
        "running" | "queued" => "시범 진행 중...",
        "completed" | "succeeded" => {
            let valid = t
                .verified_trial_receipt
                .as_ref()
                .is_some_and(|r| r.status.eq_ignore_ascii_case("valid"));
            if valid {
                "워크플로에 반영"
            } else {
                "다시 시범 실행"
            }
        }
        _ => "다시 시범 실행",
    }
}

pub(crate) fn render_workflow_dry_run_notice(
    dry: &WorkflowDryRunResponse,
    p: &'static ThemePalette,
) -> Div {
    let hdr = format!(
        "사전 점검: 총 {}단계 (승인 경계 {}건)",
        dry.steps_planned.len(),
        dry.would_require_approval.len()
    );
    let mut c = card(p, space::S1_5U, space::S0_5U)
        .child(mono(hdr, p.done).font_weight(FontWeight::SEMIBOLD));
    for s in &dry.steps_planned {
        let tag = if s.requires_approval {
            s.approval_label.as_deref().unwrap_or("승인 필요")
        } else {
            "자동"
        };
        c = c.child(mono(
            format!(
                "{}. {} [{}] · {}",
                s.step_index + 1,
                s.step_name,
                s.kind,
                tag
            ),
            p.fg3,
        ));
    }
    c
}

pub(crate) fn render_workflow_trace_box(
    bot_id: &str,
    short_id: &str,
    trace: &WorkflowRunStepsResponse,
    blocked: bool,
    p: &'static ThemePalette,
    on_complete: Arc<dyn Fn(String, String, String, bool) + Send + Sync>,
) -> Div {
    let (dfg, dbg, _) = danger_pill_colors(p);
    let run_meta = match (
        trace.workflow_run.run_number,
        trace.workflow_run.definition_version,
    ) {
        (Some(num), ver) if num > 0 && ver > 0 => format!("#{num} · v{ver} · {short_id}"),
        (Some(num), _) if num > 0 => format!("#{num} · {short_id}"),
        (_, ver) if ver > 0 => format!("v{ver} · {short_id}"),
        _ => short_id.to_string(),
    };
    let (run_glyph, run_label, run_tone) = display_state_badge(&trace.workflow_run.status);
    let mut c = card(p, space::S2U, space::S1U).child(
        div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(space::S1_5U))
            .child(
                mono(format!("실행 리플레이 {run_meta}"), p.fg)
                    .font_weight(FontWeight::BOLD)
                    .flex_1()
                    .min_w_0()
                    .truncate(),
            )
            .child(status_pill(p, run_glyph, run_label, run_tone)),
    );

    if let Some(snapshot) = trace.snapshot.as_ref()
        && !snapshot.nodes.is_empty()
    {
        c = c.child(mono(
            format!(
                "불변 스냅샷 v{} · 노드 {}개 (읽기 전용)",
                if snapshot.version > 0 {
                    snapshot.version
                } else {
                    trace.workflow_run.definition_version
                },
                snapshot.nodes.len()
            ),
            p.fg4,
        ));
        for node in &snapshot.nodes {
            let matching_step = trace.steps.iter().find(|step| {
                step.node_id.as_deref() == Some(node.node_id.as_str())
                    || step.step_name == node.step_name
            });
            let state_raw = matching_step
                .and_then(|s| s.display_state.as_deref().or(Some(s.status.as_str())))
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(if node.display_state.trim().is_empty() {
                    "not_run"
                } else {
                    node.display_state.as_str()
                });
            let (glyph, state_lbl, tone) = display_state_badge(state_raw);
            let title = if node.step_name.trim().is_empty() {
                node.node_id.clone()
            } else {
                node.step_name.clone()
            };
            let kind = if node.kind.trim().is_empty() {
                "step"
            } else {
                node.kind.as_str()
            };
            c = c.child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S1_5U))
                    .child(
                        mono(format!("{title} [{kind}]"), p.fg2)
                            .flex_1()
                            .min_w_0()
                            .truncate(),
                    )
                    .child(status_pill(p, glyph, state_lbl, tone)),
            );
        }
    }

    for step in &trace.steps {
        let line = if let Some(ds) = step.display_state.as_deref() {
            format!("{} · {ds}", format_step_trace_line(step))
        } else {
            format_step_trace_line(step)
        };
        c = c.child(mono(line, p.fg3));
    }

    for (i, h) in trace
        .handoffs
        .iter()
        .filter(|h| is_handoff_pending(&h.state))
        .enumerate()
    {
        let lbl = format_handoff_goal_summary(h).map_or_else(
            || format!("확인 대기 ({})", h.kind),
            |s| format!("확인 대기 ({}) · {}", h.kind, s),
        );
        let mut btns = div().flex_shrink_0().flex().gap(px(space::S1U));
        for (eid, txt, bg, fg, ok) in [
            (
                "bots-wf-handoff-approve",
                "승인",
                rgb(p.action_bg),
                rgb(p.action_fg),
                true,
            ),
            ("bots-wf-handoff-reject", "거절", dbg, dfg, false),
        ] {
            let (bid, rid, hid, cb) = (
                bot_id.to_string(),
                trace.workflow_run.workflow_run_id.clone(),
                h.handoff_id.clone(),
                on_complete.clone(),
            );
            let b = div()
                .id((eid, i))
                .px(px(space::S2U))
                .py(px(space::S0_5U))
                .rounded(px(radius::XS))
                .bg(bg)
                .text_size(px(type_scale::XS3))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(fg)
                .cursor_pointer();
            btns = btns.child(
                b.on_click(move |_, _, _| {
                    if !blocked {
                        cb(bid.clone(), rid.clone(), hid.clone(), ok);
                    }
                })
                .child(txt),
            );
        }
        let row = div()
            .pt(px(space::S1U))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(space::S1U));
        c = c.child(
            row.child(
                mono(lbl, p.needs)
                    .font_weight(FontWeight::SEMIBOLD)
                    .flex_1()
                    .min_w_0()
                    .truncate(),
            )
            .child(btns),
        );
    }
    c
}

#[derive(Clone)]
pub(crate) struct WorkflowTrialActions {
    pub on_primary: Arc<dyn Fn() + Send + Sync>,
    pub on_toggle_more: Rc<dyn Fn(&mut gpui::App)>,
    pub on_load_tools: Arc<dyn Fn() + Send + Sync>,
    pub on_cancel_trial: Arc<dyn Fn() + Send + Sync>,
    pub on_delete_trial: Arc<dyn Fn() + Send + Sync>,
}

fn render_trial_effect_row(
    idx: usize,
    effect: &WorkflowTrialEffect,
    p: &'static ThemePalette,
) -> gpui::Stateful<Div> {
    let summary = if !effect.target_label.trim().is_empty() {
        effect.target_label.as_str()
    } else if !effect.disposition.trim().is_empty() {
        effect.disposition.as_str()
    } else {
        effect.effect_kind.as_str()
    };
    div()
        .id(("bots-wf-trial-effect", idx))
        .w_full()
        .px(px(space::S1_5U))
        .py(px(space::S1U))
        .rounded(px(radius::XS))
        .bg(rgb(p.s2))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S1_5U))
        .child(
            mono(format!("[{}] {summary}", effect.effect_kind), p.fg2)
                .flex_1()
                .min_w_0()
                .truncate(),
        )
        .child(status_pill(
            p,
            "◎",
            if effect.dispatchable {
                "전송 가능"
            } else {
                "실제 전송 안 함 (격리됨)"
            },
            StatusTone::Idle,
        ))
}

pub(crate) fn render_workflow_trial_panel(
    idx: usize,
    trial: Option<&WorkflowTrialRecord>,
    tools: Option<&WorkflowTrialToolCatalog>,
    more_open: bool,
    blocked: bool,
    p: &'static ThemePalette,
    actions: WorkflowTrialActions,
) -> Div {
    let primary_label = trial_primary_action_label(trial);
    let is_running = trial.is_some_and(|t| {
        matches!(
            t.status.trim().to_ascii_lowercase().as_str(),
            "running" | "queued"
        )
    });
    let primary_disabled = blocked || is_running;
    let on_primary = actions.on_primary;
    let on_toggle_more = actions.on_toggle_more;
    let on_load_tools = actions.on_load_tools;
    let on_cancel_trial = actions.on_cancel_trial;
    let on_delete_trial = actions.on_delete_trial;
    let (dfg, dbg, dborder) = danger_pill_colors(p);

    let mut box_el = card(p, space::S2U, space::S1_5U).child(
        div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(space::S1_5U))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(space::S1_5U))
                    .child(
                        div()
                            .text_size(px(type_scale::XS3))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(p.fg))
                            .child("격리 시범 실행"),
                    )
                    .when_some(
                        trial.and_then(|t| t.verified_trial_receipt.as_ref()),
                        |row, receipt| {
                            let (g, l, tone) = trial_receipt_badge(&receipt.status);
                            row.child(status_pill(p, g, l, tone))
                        },
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(space::S1U))
                    .child(
                        div()
                            .id(("bots-wf-trial-primary", idx))
                            .px(px(space::S2U))
                            .py(px(space::S0_5U))
                            .rounded(px(radius::XS))
                            .bg(if primary_disabled {
                                rgb(p.s3)
                            } else {
                                rgb(p.action_bg)
                            })
                            .text_size(px(type_scale::XS3))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if primary_disabled {
                                rgb(p.fg4)
                            } else {
                                rgb(p.action_fg)
                            })
                            .when(!primary_disabled, |btn| {
                                btn.cursor_pointer().on_click(move |_, _, _| on_primary())
                            })
                            .child(primary_label),
                    )
                    .child(
                        div()
                            .id(("bots-wf-trial-more", idx))
                            .px(px(space::S1_5U))
                            .py(px(space::S0_5U))
                            .rounded(px(radius::XS))
                            .bg(rgb(p.s2))
                            .border(px(border::HAIRLINE))
                            .border_color(rgba(p.line))
                            .text_size(px(type_scale::XS3))
                            .text_color(rgb(p.fg2))
                            .cursor_pointer()
                            .on_click(move |_, _, cx| on_toggle_more(cx))
                            .child(if more_open { "접기" } else { "더 보기" }),
                    ),
            ),
    );

    if more_open {
        let has_trial = trial.is_some();
        box_el = box_el.child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .gap(px(space::S1U))
                .child(
                    div()
                        .id(("bots-wf-trial-tools", idx))
                        .px(px(space::S1_5U))
                        .py(px(space::S0_5U))
                        .rounded(px(radius::XS))
                        .bg(rgb(p.s2))
                        .border(px(border::HAIRLINE))
                        .border_color(rgba(p.line))
                        .text_size(px(type_scale::XS3))
                        .text_color(rgb(p.fg2))
                        .cursor_pointer()
                        .on_click(move |_, _, _| on_load_tools())
                        .child("도구 목록 확인"),
                )
                .when(has_trial && is_running, |row| {
                    row.child(
                        div()
                            .id(("bots-wf-trial-cancel", idx))
                            .px(px(space::S1_5U))
                            .py(px(space::S0_5U))
                            .rounded(px(radius::XS))
                            .bg(dbg)
                            .border(px(border::HAIRLINE))
                            .border_color(dborder)
                            .text_size(px(type_scale::XS3))
                            .text_color(dfg)
                            .cursor_pointer()
                            .on_click(move |_, _, _| on_cancel_trial())
                            .child("시범 취소"),
                    )
                })
                .when(has_trial, |row| {
                    row.child(
                        div()
                            .id(("bots-wf-trial-delete", idx))
                            .px(px(space::S1_5U))
                            .py(px(space::S0_5U))
                            .rounded(px(radius::XS))
                            .bg(rgb(p.s2))
                            .border(px(border::HAIRLINE))
                            .border_color(rgba(p.line))
                            .text_size(px(type_scale::XS3))
                            .text_color(rgb(p.fg2))
                            .cursor_pointer()
                            .on_click(move |_, _, _| on_delete_trial())
                            .child("시범 삭제"),
                    )
                }),
        );
    }

    if let Some(t) = trial {
        let (g, st_lbl, tone) = display_state_badge(&t.status);
        box_el = box_el.child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S1_5U))
                .child(mono(
                    format!("시범 {} · rev {}", t.trial_id, t.revision),
                    p.fg3,
                ))
                .child(status_pill(p, g, st_lbl, tone)),
        );
        for step in &t.steps {
            let state = step.state.as_str();
            let name = if step.name.trim().is_empty() {
                "단계"
            } else {
                step.name.as_str()
            };
            let detail = step
                .error_code
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .or((!step.evidence.trim().is_empty()).then_some(step.evidence.as_str()))
                .map(|s| format!(" · {s}"))
                .unwrap_or_default();
            box_el = box_el.child(mono(format!("{name} [{state}]{detail}"), p.fg3));
        }
        for (eidx, effect) in t.effects.iter().enumerate() {
            box_el = box_el.child(render_trial_effect_row(eidx, effect, p));
        }
    }

    if let Some(tool_list) = tools
        && !tool_list.tools.is_empty()
    {
        let summary: Vec<String> = tool_list
            .tools
            .iter()
            .take(6)
            .map(|t| {
                if t.trial_mode.trim().is_empty() {
                    t.tool_id.clone()
                } else {
                    format!("{}({})", t.tool_id, t.trial_mode)
                }
            })
            .collect();
        box_el = box_el.child(mono(
            format!(
                "시범 도구 {}개: {}",
                tool_list.tools.len(),
                summary.join(", ")
            ),
            p.fg4,
        ));
    }

    box_el
}
