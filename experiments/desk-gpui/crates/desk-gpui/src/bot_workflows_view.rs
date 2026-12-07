use std::sync::Arc;

pub(crate) use desk_protocol::workflows::is_workflow_run_active;
use desk_protocol::workflows::{
    format_handoff_goal_summary, format_step_trace_line, is_handoff_pending,
};
use desk_protocol::{WorkflowDryRunResponse, WorkflowRunStepsResponse};
use gpui::{
    Div, FontWeight, InteractiveElement, ParentElement, StatefulInteractiveElement, Styled, div,
    px, rgb, rgba,
};

use crate::theme::{ThemePalette, danger_pill_colors, radius, space, type_scale};

fn card(p: &'static ThemePalette, pad: f32, gap: f32) -> Div {
    div()
        .p(px(pad))
        .rounded(px(radius::SM))
        .bg(rgb(p.bg))
        .border_1()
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
    let mut c = card(p, space::S2U, space::S1U).child(
        mono(
            format!("실행 추적 {} ({})", short_id, trace.workflow_run.status),
            p.fg,
        )
        .font_weight(FontWeight::BOLD),
    );
    for step in &trace.steps {
        c = c.child(mono(format_step_trace_line(step), p.fg3));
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
