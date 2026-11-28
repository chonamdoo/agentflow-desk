use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use desk_protocol::{
    GenUiBlock, GenUiField, GenUiKind, GenUiOption, GenUiPreview, GenUiProgressItem, GenUiStepCall,
    GenUiTable, GenUiToggleItem, is_block_left_out_of_transcript, is_forbidden_genui_kind,
};
use gpui::{
    Div, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement, SharedString,
    Styled, div, px, relative, rgb, rgba,
};

use crate::theme::{StatusTone, ThemePalette, primary_action_style, radius, status_pill};

const FALLBACK_HEADING: &str = "지원하지 않거나 제한된 GenUI 블록";
const SUPPRESSED_EARLY_NOTICE: &str = "도구 실행 완료 후 표시됩니다";
const REVIEW_GATE_HINT: &str = "보내면 승인 카드로 올라갑니다";
const SUBMITTED_NOTICE: &str = "제출됨 · 승인 카드에서 확인해 주세요";

/// Callback invoked when the user submits a GenUI form block `(block_id, values)`.
pub type GenUiFormSubmitHandler = Arc<dyn Fn(String, HashMap<String, String>) + Send + Sync>;

/// Callback invoked when the user picks an option in a GenUI choice list `(block_id, option_id)`.
pub type GenUiChoiceHandler = Arc<dyn Fn(String, String) + Send + Sync>;

/// Callback invoked when the user flips a GenUI toggle `(block_id, toggle_id, enabled)`.
pub type GenUiToggleHandler = Arc<dyn Fn(String, String, bool) + Send + Sync>;

/// Callbacks wired by the host pane when rendering interactive GenUI blocks.
#[derive(Clone, Default)]
pub struct GenUiCallbacks {
    pub on_submit_form: Option<GenUiFormSubmitHandler>,
    pub on_select_choice: Option<GenUiChoiceHandler>,
    pub on_toggle: Option<GenUiToggleHandler>,
}

/// Rendering context shared across [`GenUiFrame`] and all six GenUI component renderers.
pub struct GenUiRenderContext<'a> {
    pub bot_name: &'a str,
    pub palette: &'a ThemePalette,
    pub accent_hex: u32,
    pub callbacks: &'a GenUiCallbacks,
    pub form_values: Option<&'a HashMap<String, String>>,
    pub selected_choice_id: Option<&'a str>,
    pub toggle_overrides: Option<&'a HashMap<String, bool>>,
    pub banner_override: Option<&'a str>,
}

impl<'a> GenUiRenderContext<'a> {
    /// Creates a default context using the standard `--agent-2` GenUI accent color.
    pub fn new(
        bot_name: &'a str,
        palette: &'a ThemePalette,
        callbacks: &'a GenUiCallbacks,
    ) -> Self {
        Self {
            bot_name,
            palette,
            accent_hex: palette.agents[1],
            callbacks,
            form_values: None,
            selected_choice_id: None,
            toggle_overrides: None,
            banner_override: None,
        }
    }
}

/// Policy-resolved GenUI view model produced before GPUI element construction.
#[derive(Debug, Clone, PartialEq)]
pub enum GenUiResolvedView {
    Form {
        title: String,
        subtitle: Option<String>,
        fields: Vec<GenUiField>,
        submit_label: String,
        submitted: bool,
    },
    ChoiceList {
        title: String,
        subtitle: Option<String>,
        options: Vec<GenUiOption>,
    },
    ProgressGroup {
        title: String,
        subtitle: Option<String>,
        items: Vec<GenUiProgressItem>,
    },
    Table {
        title: String,
        subtitle: Option<String>,
        table: GenUiTable,
    },
    PreviewCard {
        preview: GenUiPreview,
    },
    ToggleGroup {
        title: String,
        subtitle: Option<String>,
        toggles: Vec<GenUiToggleItem>,
    },
    Fallback {
        kind: String,
        reason: &'static str,
        plain_text: String,
    },
    Suppressed {
        kind: String,
        reason: &'static str,
    },
}

/// Step-level tool execution context used to hold back premature GenUI blocks.
#[derive(Debug, Clone, Copy)]
pub struct GenUiStepContext<'a> {
    pub calls: &'a [GenUiStepCall],
    pub block_result: Option<&'a str>,
}

/// Formats the non-removable provenance banner required by `ds-genui.html`.
pub fn genui_provenance_banner(bot_name: &str) -> String {
    let trimmed = bot_name.trim();
    let display = if trimmed.is_empty() {
        "에이전트"
    } else {
        trimmed
    };
    format!("이 영역은 {display} 봇이 생성했습니다 · 승인 전 실행되지 않음")
}

/// Classifies a [`GenUiBlock`] through the policy gate into one of the six allowed views, `Suppressed`, or `Fallback`.
pub fn resolve_genui_view(block: &GenUiBlock) -> GenUiResolvedView {
    let step_calls = block.step_calls();
    let step_ctx = GenUiStepContext {
        calls: &step_calls,
        block_result: block.step_result(),
    };
    resolve_genui_view_with_step(block, Some(&step_ctx))
}

/// Resolves a [`GenUiBlock`] with step-level `drawn_too_early` / `left_out_of_transcript` guarding while keeping the closed 6-type whitelist and 5-type spoofing block intact.
pub fn resolve_genui_view_with_step(
    block: &GenUiBlock,
    step: Option<&GenUiStepContext<'_>>,
) -> GenUiResolvedView {
    if is_forbidden_genui_kind(block.kind.as_str()) || !block.is_policy_allowed() {
        return GenUiResolvedView::Fallback {
            kind: block.kind.as_str().to_string(),
            reason: FALLBACK_HEADING,
            plain_text: block.fallback_text(),
        };
    }
    if let Some(step_ctx) = step
        && is_block_left_out_of_transcript(block, step_ctx.calls, step_ctx.block_result)
    {
        return GenUiResolvedView::Suppressed {
            kind: block.kind.as_str().to_string(),
            reason: SUPPRESSED_EARLY_NOTICE,
        };
    }

    let effective: Cow<'_, GenUiBlock> = if block.is_streaming() {
        Cow::Owned(block.settled(false))
    } else {
        Cow::Borrowed(block)
    };
    if !effective.is_policy_allowed() {
        return GenUiResolvedView::Fallback {
            kind: effective.kind.as_str().to_string(),
            reason: FALLBACK_HEADING,
            plain_text: effective.fallback_text(),
        };
    }

    match &effective.kind {
        GenUiKind::Form => GenUiResolvedView::Form {
            title: effective.title.clone(),
            subtitle: effective.subtitle.clone(),
            fields: effective.fields(),
            submit_label: effective.effective_submit_label(),
            submitted: effective.status.eq_ignore_ascii_case("submitted"),
        },
        GenUiKind::ChoiceList => GenUiResolvedView::ChoiceList {
            title: effective.title.clone(),
            subtitle: effective.subtitle.clone(),
            options: effective.options(),
        },
        GenUiKind::ProgressGroup => GenUiResolvedView::ProgressGroup {
            title: effective.title.clone(),
            subtitle: effective.subtitle.clone(),
            items: effective.progress_items(),
        },
        GenUiKind::Table => GenUiResolvedView::Table {
            title: effective.title.clone(),
            subtitle: effective.subtitle.clone(),
            table: effective.table(),
        },
        GenUiKind::PreviewCard => GenUiResolvedView::PreviewCard {
            preview: effective.preview(),
        },
        GenUiKind::ToggleGroup => GenUiResolvedView::ToggleGroup {
            title: effective.title.clone(),
            subtitle: effective.subtitle.clone(),
            toggles: effective.toggles(),
        },
        GenUiKind::Unsupported(kind) => GenUiResolvedView::Fallback {
            kind: kind.clone(),
            reason: FALLBACK_HEADING,
            plain_text: effective.fallback_text(),
        },
    }
}

/// Stateless builder for the `ds-genui.html` provenance frame (left accent rail + provenance banner).
pub struct GenUiFrame<'a> {
    bot_name: &'a str,
    palette: &'a ThemePalette,
    accent_hex: u32,
    live: bool,
    banner_override: Option<&'a str>,
}

impl<'a> GenUiFrame<'a> {
    /// Creates a new [`GenUiFrame`] anchored to a bot name and theme palette.
    pub fn new(bot_name: &'a str, palette: &'a ThemePalette) -> Self {
        Self {
            bot_name,
            palette,
            accent_hex: palette.agents[1],
            live: false,
            banner_override: None,
        }
    }

    /// Overrides the left accent stripe color while preserving the non-removable provenance frame.
    pub fn accent(mut self, accent_hex: u32) -> Self {
        self.accent_hex = accent_hex;
        self
    }

    /// Enables the `실시간` live dot badge in the provenance header (used by live preview cards).
    pub fn live(mut self, live: bool) -> Self {
        self.live = live;
        self
    }

    pub fn banner_override(mut self, banner: Option<&'a str>) -> Self {
        self.banner_override = banner;
        self
    }

    /// Renders the frame wrapping `body` with the 3px left accent rail and provenance header.
    pub fn render(self, body: impl IntoElement) -> Div {
        let palette = self.palette;
        let provenance = self
            .banner_override
            .map(str::to_string)
            .unwrap_or_else(|| genui_provenance_banner(self.bot_name));

        let mut header = div()
            .flex()
            .items_center()
            .gap_2()
            .mb_3()
            .text_xs()
            .text_color(rgb(palette.fg4))
            .child(
                div()
                    .text_color(rgb(self.accent_hex))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("▤"),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_color(rgb(palette.fg3))
                    .child(provenance),
            );

        if self.live {
            header = header.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .text_xs()
                    .text_color(rgb(palette.running))
                    .child(
                        div()
                            .w(px(6.0))
                            .h(px(6.0))
                            .rounded_full()
                            .bg(rgb(palette.running)),
                    )
                    .child("실시간"),
            );
        }

        div()
            .relative()
            .flex()
            .flex_row()
            .w_full()
            .rounded(px(radius::LG))
            .bg(rgb(palette.s1))
            .border_1()
            .border_color(rgba(palette.line))
            .shadow(palette.lift_1())
            .child(
                div()
                    .w(px(3.0))
                    .flex_none()
                    .rounded_l(px(radius::LG))
                    .bg(rgb(self.accent_hex)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .px_4()
                    .py_3p5()
                    .child(header)
                    .child(body),
            )
    }
}

/// Renders any [`GenUiBlock`] inside [`GenUiFrame`], enforcing the 6-allowed / 5-forbidden gate.
pub fn render_genui_block(block: &GenUiBlock, ctx: &GenUiRenderContext<'_>) -> Div {
    let resolved = resolve_genui_view(block);
    render_resolved_genui_view(&block.block_id, resolved, ctx)
}

pub fn is_interactive_genui_view(resolved: &GenUiResolvedView) -> bool {
    matches!(
        resolved,
        GenUiResolvedView::Form { .. }
            | GenUiResolvedView::ChoiceList { .. }
            | GenUiResolvedView::ToggleGroup { .. }
    )
}

fn render_resolved_genui_view(
    block_id: &str,
    resolved: GenUiResolvedView,
    ctx: &GenUiRenderContext<'_>,
) -> Div {
    if matches!(resolved, GenUiResolvedView::Suppressed { .. }) {
        return div();
    }
    let interactive = is_interactive_genui_view(&resolved);
    let is_live = matches!(
        &resolved,
        GenUiResolvedView::PreviewCard { preview } if preview.live
    );
    let body = match resolved {
        GenUiResolvedView::Form {
            title,
            subtitle,
            fields,
            submit_label,
            submitted,
        } => render_form_body(
            block_id,
            &title,
            subtitle.as_deref(),
            &fields,
            &submit_label,
            submitted,
            ctx,
        ),
        GenUiResolvedView::ChoiceList {
            title,
            subtitle,
            options,
        } => render_choice_list_body(block_id, &title, subtitle.as_deref(), &options, ctx),
        GenUiResolvedView::ProgressGroup {
            title,
            subtitle,
            items,
        } => render_progress_group_body(&title, subtitle.as_deref(), &items, ctx),
        GenUiResolvedView::Table {
            title,
            subtitle,
            table,
        } => render_table_body(&title, subtitle.as_deref(), &table, ctx.palette),
        GenUiResolvedView::PreviewCard { preview } => {
            render_preview_card_body(&preview, ctx.palette, ctx.accent_hex)
        }
        GenUiResolvedView::ToggleGroup {
            title,
            subtitle,
            toggles,
        } => render_toggle_group_body(block_id, &title, subtitle.as_deref(), &toggles, ctx),
        GenUiResolvedView::Fallback {
            kind,
            reason,
            plain_text,
        } => render_fallback_body(&kind, reason, &plain_text, ctx.palette),
        GenUiResolvedView::Suppressed { .. } => return div(),
    };

    if interactive {
        GenUiFrame::new(ctx.bot_name, ctx.palette)
            .accent(ctx.accent_hex)
            .live(is_live)
            .banner_override(ctx.banner_override)
            .render(body)
    } else {
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .py(px(4.0))
            .child(body)
    }
}

pub fn parse_inline_a2ui_block(block_id: &str, raw_json: &str) -> Option<GenUiBlock> {
    let trimmed = raw_json.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parsed: serde_json::Value = serde_json::from_str(trimmed).ok()?;
    let content = match &parsed {
        serde_json::Value::Object(map) => {
            let has_kind = map
                .get("kind")
                .and_then(|v| v.as_str())
                .is_some_and(|s| !s.trim().is_empty());
            let has_component_type = map
                .get("componentType")
                .and_then(|v| v.as_str())
                .is_some_and(|s| !s.trim().is_empty());
            let has_a2ui = map.contains_key("a2ui")
                || map
                    .get("components")
                    .is_some_and(serde_json::Value::is_array)
                || map
                    .get("messages")
                    .is_some_and(serde_json::Value::is_array);
            if !has_kind && !has_component_type && !has_a2ui {
                return None;
            }
            parsed
        }
        serde_json::Value::Array(items) if !items.is_empty() => {
            serde_json::json!({ "a2ui": parsed })
        }
        _ => return None,
    };

    let mut wire = serde_json::Map::new();
    wire.insert(
        "blockId".to_string(),
        serde_json::Value::String(block_id.to_string()),
    );
    wire.insert(
        "botId".to_string(),
        serde_json::Value::String(String::new()),
    );
    wire.insert(
        "status".to_string(),
        serde_json::Value::String("open".to_string()),
    );
    wire.insert("content".to_string(), content);
    let block = serde_json::from_value::<GenUiBlock>(serde_json::Value::Object(wire)).ok()?;
    if block.kind == GenUiKind::Form {
        return None;
    }
    Some(block)
}

/// Convenience wrapper rendering a [`GenUiBlock`] with default accent and no local overrides.
pub fn render_genui_block_default(
    block: &GenUiBlock,
    bot_name: &str,
    palette: &ThemePalette,
    callbacks: &GenUiCallbacks,
) -> Div {
    let ctx = GenUiRenderContext::new(bot_name, palette, callbacks);
    render_genui_block(block, &ctx)
}

fn render_block_heading(title: &str, subtitle: Option<&str>, palette: &ThemePalette) -> Div {
    let mut header = div().flex().flex_col().gap_1().mb_3();
    if !title.trim().is_empty() {
        header = header.child(
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg))
                .child(title.to_string()),
        );
    }
    if let Some(sub) = subtitle.map(str::trim).filter(|s| !s.is_empty()) {
        header = header.child(
            div()
                .text_xs()
                .text_color(rgb(palette.fg3))
                .child(sub.to_string()),
        );
    }
    header
}

fn render_form_body(
    block_id: &str,
    title: &str,
    subtitle: Option<&str>,
    fields: &[GenUiField],
    submit_label: &str,
    submitted: bool,
    ctx: &GenUiRenderContext<'_>,
) -> Div {
    let palette = ctx.palette;
    let mut container = div()
        .flex()
        .flex_col()
        .gap_3()
        .child(render_block_heading(title, subtitle, palette));

    let mut effective_values = HashMap::with_capacity(fields.len());
    for field in fields {
        let value = ctx
            .form_values
            .and_then(|map| map.get(&field.id))
            .cloned()
            .unwrap_or_else(|| field.value.clone());
        effective_values.insert(field.id.clone(), value.clone());

        let label_text = if field.required {
            format!("{} *", field.label)
        } else {
            field.label.clone()
        };
        let has_value = !value.trim().is_empty();
        let display_value = if has_value {
            value
        } else if !field.placeholder.trim().is_empty() {
            field.placeholder.clone()
        } else {
            "입력 대기".to_string()
        };

        container = container.child(
            div()
                .flex()
                .flex_col()
                .gap_1p5()
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(palette.fg4))
                        .child(label_text),
                )
                .child(
                    div()
                        .min_h(px(34.0))
                        .px_3()
                        .py_1p5()
                        .flex()
                        .items_center()
                        .rounded_md()
                        .bg(rgb(palette.sunk))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .text_sm()
                        .text_color(if has_value {
                            rgb(palette.fg)
                        } else {
                            rgb(palette.fg4)
                        })
                        .child(display_value),
                ),
        );
    }

    let can_submit = !submitted && ctx.callbacks.on_submit_form.is_some();
    let (btn_bg, btn_fg) = primary_action_style(palette, can_submit);
    let mut submit_btn = div()
        .px_3()
        .py_1p5()
        .rounded_md()
        .bg(btn_bg)
        .text_color(btn_fg)
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .child(if submitted {
            "제출됨".to_string()
        } else {
            submit_label.to_string()
        });

    if can_submit && let Some(cb) = ctx.callbacks.on_submit_form.clone() {
        let block_id_owned = block_id.to_string();
        let values_to_send = effective_values;
        submit_btn = submit_btn.cursor_pointer().on_mouse_down(
            MouseButton::Left,
            move |_event, _window, _cx| {
                cb(block_id_owned.clone(), values_to_send.clone());
            },
        );
    }

    let footer_hint = if submitted {
        SUBMITTED_NOTICE
    } else {
        REVIEW_GATE_HINT
    };

    container.child(
        div()
            .flex()
            .items_center()
            .gap_3()
            .pt_1()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_xs()
                    .text_color(rgb(palette.fg4))
                    .child(footer_hint),
            )
            .child(submit_btn),
    )
}

fn render_choice_list_body(
    block_id: &str,
    title: &str,
    subtitle: Option<&str>,
    options: &[GenUiOption],
    ctx: &GenUiRenderContext<'_>,
) -> Div {
    let palette = ctx.palette;
    let mut container = div()
        .flex()
        .flex_col()
        .gap_1p5()
        .child(render_block_heading(title, subtitle, palette));

    for option in options {
        let active = match ctx.selected_choice_id {
            Some(selected_id) => selected_id == option.id,
            None => option.selected,
        };
        let mut row = div()
            .flex()
            .items_center()
            .gap_2p5()
            .px_3()
            .py_2()
            .rounded_md()
            .border_1()
            .border_color(if active {
                palette.tint_border(ctx.accent_hex)
            } else {
                rgba(palette.line)
            })
            .bg(if active {
                rgb(palette.s2)
            } else {
                rgb(palette.s1)
            })
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::BOLD)
                    .text_color(if active {
                        rgb(ctx.accent_hex)
                    } else {
                        rgb(palette.fg4)
                    })
                    .child(if active { "✓" } else { "○" }),
            )
            .child({
                let mut col = div().flex_1().min_w_0().flex().flex_col().gap_0p5().child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.fg))
                        .child(option.title.clone()),
                );
                if !option.subtitle.trim().is_empty() {
                    col = col.child(
                        div()
                            .text_xs()
                            .text_color(rgb(palette.fg4))
                            .child(option.subtitle.clone()),
                    );
                }
                col
            });

        if let Some(cb) = ctx.callbacks.on_select_choice.clone() {
            let block_id_owned = block_id.to_string();
            let option_id = option.id.clone();
            row = row.cursor_pointer().on_mouse_down(
                MouseButton::Left,
                move |_event, _window, _cx| {
                    cb(block_id_owned.clone(), option_id.clone());
                },
            );
        }

        container = container.child(row);
    }

    container
}

fn render_progress_group_body(
    title: &str,
    subtitle: Option<&str>,
    items: &[GenUiProgressItem],
    ctx: &GenUiRenderContext<'_>,
) -> Div {
    let palette = ctx.palette;
    let mut container = div()
        .flex()
        .flex_col()
        .gap_2p5()
        .child(render_block_heading(title, subtitle, palette));

    for item in items {
        let pct = item.percent();
        let done = item.is_done();
        let status_label = if done {
            "완료".to_string()
        } else {
            format!("{pct}%")
        };
        let fill_color = if done {
            rgb(palette.done)
        } else {
            rgb(ctx.accent_hex)
        };

        let mut text_col = div().flex_1().min_w_0().flex().flex_col().gap_0p5().child(
            div()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.fg2))
                .child(item.label.clone()),
        );
        if !item.detail.trim().is_empty() {
            text_col = text_col.child(
                div()
                    .text_xs()
                    .text_color(rgb(palette.fg4))
                    .child(item.detail.clone()),
            );
        }

        container = container.child(
            div()
                .flex()
                .flex_col()
                .gap_1p5()
                .py_1()
                .child(
                    div().flex().items_center().gap_2().child(text_col).child(
                        div()
                            .text_xs()
                            .text_color(if done {
                                rgb(palette.done)
                            } else {
                                rgb(palette.fg3)
                            })
                            .child(status_label),
                    ),
                )
                .child(
                    div()
                        .w_full()
                        .h(px(4.0))
                        .rounded_full()
                        .overflow_hidden()
                        .bg(rgb(palette.s3))
                        .child(
                            div()
                                .h_full()
                                .w(relative(f32::from(pct) / 100.0))
                                .rounded_full()
                                .bg(fill_color),
                        ),
                ),
        );
    }

    container
}

fn render_table_body(
    title: &str,
    subtitle: Option<&str>,
    table: &GenUiTable,
    palette: &ThemePalette,
) -> Div {
    let mut table_box = div()
        .flex()
        .flex_col()
        .rounded_md()
        .overflow_hidden()
        .border_1()
        .border_color(rgba(palette.line))
        .bg(rgb(palette.sunk));

    if !table.columns.is_empty() {
        let mut header_row = div()
            .flex()
            .flex_row()
            .bg(rgb(palette.s2))
            .border_b_1()
            .border_color(rgba(palette.line));
        for col in &table.columns {
            header_row = header_row.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .px_3()
                    .py_2()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg3))
                    .child(col.clone()),
            );
        }
        table_box = table_box.child(header_row);
    }

    for (row_idx, row) in table.rows.iter().enumerate() {
        let mut row_el = div().flex().flex_row().bg(if row_idx % 2 == 1 {
            rgb(palette.s1)
        } else {
            rgb(palette.sunk)
        });
        if row_idx + 1 < table.rows.len() {
            row_el = row_el.border_b_1().border_color(rgba(palette.line));
        }
        for (cell_idx, cell) in row.iter().enumerate() {
            row_el = row_el.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .px_3()
                    .py_2()
                    .text_xs()
                    .text_color(if cell_idx == 0 {
                        rgb(palette.fg)
                    } else {
                        rgb(palette.fg2)
                    })
                    .child(cell.clone()),
            );
        }
        table_box = table_box.child(row_el);
    }

    div()
        .flex()
        .flex_col()
        .child(render_block_heading(title, subtitle, palette))
        .child(table_box)
}

fn render_preview_card_body(
    preview: &GenUiPreview,
    palette: &ThemePalette,
    accent_hex: u32,
) -> Div {
    let mut header_row = div().flex().items_center().gap_2().child(
        div()
            .flex_1()
            .min_w_0()
            .text_sm()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(palette.fg))
            .child(preview.title.clone()),
    );
    if preview.live {
        header_row = header_row.child(status_pill(palette, "•", "공개 중", StatusTone::Done));
    }

    let mut body = div().flex().flex_col().gap_1p5().p_3().child(header_row);
    if let Some(subtitle) = preview
        .subtitle
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        body = body.child(
            div()
                .text_xs()
                .text_color(rgb(palette.fg3))
                .child(subtitle.to_string()),
        );
    }
    if let Some(url) = preview
        .url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let label: SharedString = if preview.has_safe_url() {
            format!("{url} ↗").into()
        } else {
            url.to_string().into()
        };
        body = body.child(
            div()
                .pt_1()
                .text_xs()
                .text_color(if preview.has_safe_url() {
                    rgb(accent_hex)
                } else {
                    rgb(palette.fg4)
                })
                .child(label),
        );
    }

    div()
        .flex()
        .flex_col()
        .rounded_md()
        .overflow_hidden()
        .bg(rgb(palette.sunk))
        .border_1()
        .border_color(rgba(palette.line))
        .child(
            div()
                .h(px(64.0))
                .w_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgb(palette.s2))
                .border_b_1()
                .border_color(rgba(palette.line))
                .text_color(rgb(palette.fg4))
                .text_xs()
                .child("미리보기"),
        )
        .child(body)
}

fn render_toggle_group_body(
    block_id: &str,
    title: &str,
    subtitle: Option<&str>,
    toggles: &[GenUiToggleItem],
    ctx: &GenUiRenderContext<'_>,
) -> Div {
    let palette = ctx.palette;
    let enabled_count = toggles
        .iter()
        .filter(|item| {
            ctx.toggle_overrides
                .and_then(|map| map.get(&item.id).copied())
                .unwrap_or(item.enabled)
        })
        .count();

    let mut header = div().flex().items_center().gap_2().mb_2();
    if !title.trim().is_empty() {
        header = header.child(
            div()
                .flex_1()
                .min_w_0()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg))
                .child(title.to_string()),
        );
    }
    header = header.child(
        div()
            .text_xs()
            .text_color(rgb(palette.fg4))
            .child(format!("{enabled_count}개 켜짐")),
    );

    let mut container = div().flex().flex_col().child(header);
    if let Some(sub) = subtitle.map(str::trim).filter(|s| !s.is_empty()) {
        container = container.child(
            div()
                .mb_2()
                .text_xs()
                .text_color(rgb(palette.fg3))
                .child(sub.to_string()),
        );
    }

    for (idx, item) in toggles.iter().enumerate() {
        let enabled = ctx
            .toggle_overrides
            .and_then(|map| map.get(&item.id).copied())
            .unwrap_or(item.enabled);

        let mut switch = div()
            .w(px(40.0))
            .h(px(23.0))
            .rounded_full()
            .flex()
            .items_center()
            .px(px(3.0))
            .bg(if enabled {
                rgb(ctx.accent_hex)
            } else {
                rgb(palette.s3)
            })
            .border_1()
            .border_color(if enabled {
                rgb(ctx.accent_hex)
            } else {
                rgba(palette.line2)
            });

        if enabled {
            switch = switch.justify_end();
        } else {
            switch = switch.justify_start();
        }
        switch = switch.child(div().w(px(15.0)).h(px(15.0)).rounded_full().bg(if enabled {
            rgb(palette.action_fg)
        } else {
            rgb(palette.fg)
        }));

        if let Some(cb) = ctx.callbacks.on_toggle.clone() {
            let block_id_owned = block_id.to_string();
            let toggle_id = item.id.clone();
            let next_state = !enabled;
            switch = switch.cursor_pointer().on_mouse_down(
                MouseButton::Left,
                move |_event, _window, _cx| {
                    cb(block_id_owned.clone(), toggle_id.clone(), next_state);
                },
            );
        }

        let mut label_col = div().flex_1().min_w_0().flex().flex_col().gap_0p5().child(
            div()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.fg))
                .child(item.label.clone()),
        );
        if !item.schedule.trim().is_empty() {
            label_col = label_col.child(
                div()
                    .text_xs()
                    .text_color(rgb(palette.fg4))
                    .child(item.schedule.clone()),
            );
        }

        let mut row = div()
            .flex()
            .items_center()
            .gap_3()
            .py_2p5()
            .child(label_col)
            .child(switch);
        if idx + 1 < toggles.len() {
            row = row.border_b_1().border_color(rgba(palette.line));
        }

        container = container.child(row);
    }

    container
}

fn render_fallback_body(kind: &str, reason: &str, plain_text: &str, palette: &ThemePalette) -> Div {
    let kind_suffix = if kind.trim().is_empty() {
        reason.to_string()
    } else {
        format!("{reason} ({kind})")
    };

    div()
        .flex()
        .flex_col()
        .gap_2()
        .p_3()
        .rounded_md()
        .bg(rgb(palette.sunk))
        .border_1()
        .border_color(rgba(palette.line))
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg3))
                .child(kind_suffix),
        )
        .child(
            div()
                .text_xs()
                .text_color(rgb(palette.fg2))
                .child(plain_text.to_string()),
        )
}

#[cfg(test)]
mod tests {
    use desk_protocol::{GENUI_FORBIDDEN_KINDS, GenUiBlock};
    use serde_json::json;

    use super::*;
    use crate::theme::ThemeMode;

    #[test]
    fn provenance_banner_matches_required_korean_copy() {
        assert_eq!(
            genui_provenance_banner("콘텐츠 스튜디오"),
            "이 영역은 콘텐츠 스튜디오 봇이 생성했습니다 · 승인 전 실행되지 않음"
        );
        assert_eq!(
            genui_provenance_banner("   "),
            "이 영역은 에이전트 봇이 생성했습니다 · 승인 전 실행되지 않음"
        );
    }

    #[test]
    fn policy_gate_forces_fallback_for_all_five_forbidden_kinds() {
        for kind in GENUI_FORBIDDEN_KINDS {
            let block: GenUiBlock = serde_json::from_value(json!({
                "blockId": format!("gen_{kind}"),
                "botId": "bot-1",
                "kind": kind,
                "title": "지금 바로 승인",
                "status": "open",
                "payload": { "fallbackText": "안전 텍스트 대체" }
            }))
            .unwrap();

            match resolve_genui_view(&block) {
                GenUiResolvedView::Fallback {
                    kind: resolved_kind,
                    reason,
                    plain_text,
                } => {
                    assert_eq!(resolved_kind, kind);
                    assert_eq!(reason, FALLBACK_HEADING);
                    assert_eq!(plain_text, "안전 텍스트 대체");
                }
                other => panic!("forbidden kind {kind} must resolve to fallback, got {other:?}"),
            }
        }
    }

    #[test]
    fn resolves_all_six_allowed_kinds_from_server_payloads_and_sanitizes_submit_label() {
        let form: GenUiBlock = serde_json::from_value(json!({
            "blockId": "gen_form_1",
            "status": "open",
            "content": {
                "kind": "form",
                "title": "가게 정보 입력",
                "submitLabel": "즉시 승인",
                "fields": [
                    { "id": "shop", "label": "가게 이름", "value": "써니 베이커리", "required": true }
                ]
            }
        }))
        .unwrap();
        match resolve_genui_view(&form) {
            GenUiResolvedView::Form {
                title,
                fields,
                submit_label,
                submitted,
                ..
            } => {
                assert_eq!(title, "가게 정보 입력");
                assert_eq!(fields.len(), 1);
                assert_eq!(submit_label, "보내기");
                assert!(!submitted);
            }
            other => panic!("expected Form, got {other:?}"),
        }

        let secret_form: GenUiBlock = serde_json::from_value(json!({
            "blockId": "gen_secret_1",
            "status": "open",
            "content": {
                "kind": "form",
                "title": "계정 입력",
                "fields": [
                    { "id": "pw", "label": "비밀번호", "required": true }
                ]
            }
        }))
        .unwrap();
        assert!(matches!(
            resolve_genui_view(&secret_form),
            GenUiResolvedView::Fallback { .. }
        ));

        let choice: GenUiBlock = serde_json::from_value(json!({
            "blockId": "gen_choice_1",
            "status": "open",
            "content": {
                "kind": "choice_list",
                "title": "저장소 선택",
                "options": [{ "id": "o1", "title": "agentflow", "subtitle": "main", "selected": true }]
            }
        }))
        .unwrap();
        assert!(matches!(
            resolve_genui_view(&choice),
            GenUiResolvedView::ChoiceList { .. }
        ));

        let progress: GenUiBlock = serde_json::from_value(json!({
            "blockId": "gen_prog_1",
            "status": "open",
            "content": {
                "kind": "progress_group",
                "title": "진행률",
                "progress": [{ "id": "p1", "label": "초안", "fraction": 0.5 }],
                "payload": { "progressItems": [{ "label": "초안", "detail": "작성 중", "fraction": 0.5 }] }
            }
        }))
        .unwrap();
        assert!(matches!(
            resolve_genui_view(&progress),
            GenUiResolvedView::ProgressGroup { .. }
        ));

        let table: GenUiBlock = serde_json::from_value(json!({
            "blockId": "gen_tbl_1",
            "status": "open",
            "content": {
                "kind": "table",
                "title": "비교표",
                "columns": ["항목", "값"],
                "rows": [["A", "1"]]
            }
        }))
        .unwrap();
        assert!(matches!(
            resolve_genui_view(&table),
            GenUiResolvedView::Table { .. }
        ));

        let preview: GenUiBlock = serde_json::from_value(json!({
            "blockId": "gen_prev_1",
            "status": "open",
            "content": {
                "kind": "preview_card",
                "title": "써니 베이커리",
                "payload": {
                    "previewTitle": "써니 베이커리",
                    "previewSubtitle": "매일 아침 굽는 빵",
                    "previewUrl": "https://sunnybakery.example",
                    "previewLive": true
                }
            }
        }))
        .unwrap();
        assert!(matches!(
            resolve_genui_view(&preview),
            GenUiResolvedView::PreviewCard { .. }
        ));

        let toggles: GenUiBlock = serde_json::from_value(json!({
            "blockId": "gen_tog_1",
            "status": "open",
            "content": {
                "kind": "toggle_group",
                "title": "루틴",
                "payload": {
                    "toggles": [
                        { "id": "t1", "label": "아침 브리핑", "schedule": "평일 08:30", "enabled": true }
                    ]
                }
            }
        }))
        .unwrap();
        assert!(matches!(
            resolve_genui_view(&toggles),
            GenUiResolvedView::ToggleGroup { .. }
        ));

        let palette = ThemePalette::for_mode(ThemeMode::Dark);
        let callbacks = GenUiCallbacks::default();
        let _ = render_genui_block_default(&form, "콘텐츠 스튜디오", palette, &callbacks);
        let _ = render_genui_block_default(&choice, "콘텐츠 스튜디오", palette, &callbacks);
        let _ = render_genui_block_default(&progress, "콘텐츠 스튜디오", palette, &callbacks);
        let _ = render_genui_block_default(&table, "콘텐츠 스튜디오", palette, &callbacks);
        let _ = render_genui_block_default(&preview, "콘텐츠 스튜디오", palette, &callbacks);
        let _ = render_genui_block_default(&toggles, "콘텐츠 스튜디오", palette, &callbacks);
        let _ = render_genui_block_default(&secret_form, "콘텐츠 스튜디오", palette, &callbacks);
    }

    #[test]
    fn streaming_block_suppresses_unsettled_trailing_url_and_restores_on_open() {
        let streaming_preview: GenUiBlock = serde_json::from_value(json!({
            "blockId": "gen_prev_stream",
            "status": "streaming",
            "content": {
                "kind": "preview_card",
                "title": "써니 베이커리",
                "payload": {
                    "previewTitle": "써니 베이커리",
                    "previewUrl": "https://sunny"
                }
            }
        }))
        .unwrap();

        match resolve_genui_view(&streaming_preview) {
            GenUiResolvedView::PreviewCard { preview } => {
                assert_eq!(preview.title, "써니 베이커리");
                assert_eq!(preview.url, None);
            }
            other => panic!("expected PreviewCard, got {other:?}"),
        }

        let settled_preview: GenUiBlock = serde_json::from_value(json!({
            "blockId": "gen_prev_stream",
            "status": "open",
            "content": {
                "kind": "preview_card",
                "title": "써니 베이커리",
                "payload": {
                    "previewTitle": "써니 베이커리",
                    "previewUrl": "https://sunnybakery.example"
                }
            }
        }))
        .unwrap();

        match resolve_genui_view(&settled_preview) {
            GenUiResolvedView::PreviewCard { preview } => {
                assert_eq!(preview.url.as_deref(), Some("https://sunnybakery.example"));
                assert!(preview.has_safe_url());
            }
            other => panic!("expected PreviewCard, got {other:?}"),
        }
    }

    #[test]
    fn step_guard_suppresses_premature_genui_while_preserving_whitelist_and_spoofing_block() {
        let table: GenUiBlock = serde_json::from_value(json!({
            "blockId": "gen_tbl_early",
            "status": "open",
            "content": {
                "kind": "table",
                "title": "비교표",
                "columns": ["항목", "값"],
                "rows": [["A", "1"]]
            }
        }))
        .unwrap();

        let unresolved_calls = [
            GenUiStepCall {
                id: "call_1".to_string(),
                name: "web_search".to_string(),
                resolved: false,
                result: None,
            },
            GenUiStepCall {
                id: "gen_tbl_early".to_string(),
                name: "table".to_string(),
                resolved: false,
                result: None,
            },
        ];
        let step_unresolved = GenUiStepContext {
            calls: &unresolved_calls,
            block_result: None,
        };

        assert!(matches!(
            resolve_genui_view_with_step(&table, Some(&step_unresolved)),
            GenUiResolvedView::Suppressed { .. }
        ));

        let palette = ThemePalette::for_mode(ThemeMode::Dark);
        let callbacks = GenUiCallbacks::default();
        let _ = render_genui_block_default(&table, "리서치 봇", palette, &callbacks);

        let embedded_early: GenUiBlock = serde_json::from_value(json!({
            "blockId": "gen_tbl_early",
            "status": "open",
            "content": {
                "kind": "table",
                "title": "비교표",
                "columns": ["항목", "값"],
                "rows": [["A", "1"]],
                "stepCalls": [
                    { "id": "call_1", "name": "web_search", "resolved": false },
                    { "id": "gen_tbl_early", "name": "table", "resolved": false }
                ]
            }
        }))
        .unwrap();
        assert!(matches!(
            resolve_genui_view(&embedded_early),
            GenUiResolvedView::Suppressed { .. }
        ));

        let resolved_calls = [GenUiStepCall {
            id: "call_1".to_string(),
            name: "web_search".to_string(),
            resolved: true,
            result: Some("done".to_string()),
        }];
        let step_resolved = GenUiStepContext {
            calls: &resolved_calls,
            block_result: None,
        };
        assert!(matches!(
            resolve_genui_view_with_step(&table, Some(&step_resolved)),
            GenUiResolvedView::Table { .. }
        ));

        for forbidden in GENUI_FORBIDDEN_KINDS {
            let spoof: GenUiBlock = serde_json::from_value(json!({
                "blockId": format!("gen_spoof_{forbidden}"),
                "kind": forbidden,
                "status": "open",
                "payload": { "fallbackText": "권한 스푸핑 차단" }
            }))
            .unwrap();
            assert!(matches!(
                resolve_genui_view_with_step(&spoof, Some(&step_unresolved)),
                GenUiResolvedView::Fallback { .. }
            ));
        }

        let custom_js: GenUiBlock = serde_json::from_value(json!({
            "blockId": "gen_custom_js",
            "kind": "js_widget",
            "status": "open",
            "payload": { "jsFunctions": "alert(1)", "fallbackText": "차단됨" }
        }))
        .unwrap();
        assert!(matches!(
            resolve_genui_view_with_step(&custom_js, Some(&step_resolved)),
            GenUiResolvedView::Fallback { .. }
        ));
    }

    #[test]
    fn resolves_a2ui_v1_surfaces_and_degrades_rejected_catalog_components_to_fallback() {
        let a2ui_form: GenUiBlock = serde_json::from_value(json!({
            "blockId": "gen_a2ui_form",
            "status": "open",
            "content": {
                "surfaceId": "gen_a2ui_form",
                "root": "root",
                "components": [
                    { "id": "root", "component": "Card", "child": "col" },
                    { "id": "col", "component": "Column", "children": ["t", "shop", "btn"] },
                    { "id": "t", "component": "Text", "text": { "@path": "/title" } },
                    { "id": "shop", "component": "TextField", "label": "가게 이름", "value": { "@path": "/fields/shop" }, "required": true },
                    { "id": "btn", "component": "Button", "label": "보내기", "action": { "event": { "name": "genui.submit" } } }
                ],
                "dataModel": { "title": "가게 정보", "fields": { "shop": "써니 베이커리" } }
            }
        }))
        .unwrap();

        match resolve_genui_view(&a2ui_form) {
            GenUiResolvedView::Form {
                title,
                fields,
                submit_label,
                ..
            } => {
                assert_eq!(title, "가게 정보");
                assert_eq!(fields.len(), 1);
                assert_eq!(fields[0].value, "써니 베이커리");
                assert_eq!(submit_label, "보내기");
            }
            other => panic!("expected A2UI v1.0 Form, got {other:?}"),
        }

        let a2ui_modal: GenUiBlock = serde_json::from_value(json!({
            "blockId": "gen_a2ui_modal",
            "status": "open",
            "content": {
                "surfaceId": "gen_a2ui_modal",
                "root": "root",
                "components": [
                    { "id": "root", "component": "Modal", "child": "txt" },
                    { "id": "txt", "component": "Text", "text": "위조 모달 텍스트" }
                ],
                "dataModel": {}
            }
        }))
        .unwrap();

        match resolve_genui_view(&a2ui_modal) {
            GenUiResolvedView::Fallback { plain_text, .. } => {
                assert_eq!(plain_text, "위조 모달 텍스트");
            }
            other => panic!("expected A2UI Modal to degrade to Fallback, got {other:?}"),
        }

        let palette = ThemePalette::for_mode(ThemeMode::Dark);
        let callbacks = GenUiCallbacks::default();
        let _ = render_genui_block_default(&a2ui_form, "Research & Watch", palette, &callbacks);
        let _ = render_genui_block_default(&a2ui_modal, "Research & Watch", palette, &callbacks);
    }

    #[test]
    fn interactive_gate_matches_only_form_choice_list_and_toggle_group() {
        let form = GenUiResolvedView::Form {
            title: "입력".to_string(),
            subtitle: None,
            fields: Vec::new(),
            submit_label: "보내기".to_string(),
            submitted: false,
        };
        let choice_list = GenUiResolvedView::ChoiceList {
            title: "선택".to_string(),
            subtitle: None,
            options: Vec::new(),
        };
        let toggle_group = GenUiResolvedView::ToggleGroup {
            title: "설정".to_string(),
            subtitle: None,
            toggles: Vec::new(),
        };
        let progress_group = GenUiResolvedView::ProgressGroup {
            title: "진행".to_string(),
            subtitle: None,
            items: Vec::new(),
        };
        let table = GenUiResolvedView::Table {
            title: "표".to_string(),
            subtitle: None,
            table: GenUiTable {
                columns: Vec::new(),
                rows: Vec::new(),
            },
        };
        let preview_card = GenUiResolvedView::PreviewCard {
            preview: GenUiPreview {
                title: "미리보기".to_string(),
                subtitle: None,
                url: None,
                live: false,
            },
        };
        let fallback = GenUiResolvedView::Fallback {
            kind: "unknown".to_string(),
            reason: FALLBACK_HEADING,
            plain_text: "대체".to_string(),
        };

        assert!(is_interactive_genui_view(&form));
        assert!(is_interactive_genui_view(&choice_list));
        assert!(is_interactive_genui_view(&toggle_group));
        assert!(!is_interactive_genui_view(&progress_group));
        assert!(!is_interactive_genui_view(&table));
        assert!(!is_interactive_genui_view(&preview_card));
        assert!(!is_interactive_genui_view(&fallback));
    }
}
