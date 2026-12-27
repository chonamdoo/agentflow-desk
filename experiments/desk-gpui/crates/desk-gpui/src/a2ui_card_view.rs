use std::sync::Arc;

use desk_protocol::{
    A2UI_REFUSAL_LINE, A2UiCardReply, A2UiCardState, A2UiCardView, A2UiComponentNode,
    A2UiComposedCard, A2UiMediaKind,
};
use gpui::{
    AnyElement, Div, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    SharedString, Styled, div, prelude::*, px, relative, rgb, rgba,
};

use crate::genui_view::{
    CardTextField, GenUiClickAction, GenUiRenderContext, SUBMITTED_NOTICE, get_form_draft_values,
    render_card_text_field, render_markdown_preview_lines, set_form_draft_field,
};
use crate::icons::{IconName, icon_svg};
use crate::theme::{
    MONO_FONT_FAMILY, ThemePalette, border, component_size, genui, nara_layout, opacity,
    primary_action_style, radius, space, type_scale,
};
use crate::ui_components::{render_row_between, render_wrap_row};

const PAGE_KEY: &str = "\0page";
const FOLD_KEY: &str = "\0fold";
const FOLD_OPEN: &str = "open";
const READONLY_NOTICE: &str = "읽기 전용이라 답을 보낼 수 없어요";
const SENT_NOTICE: &str = "보냈어요.";
const MISSING_PREFIX: &str = "먼저 채워 주세요";
const ONE_LINE_CHARS: usize = 24;
const EMPTY_VALUE: &str = "비어 있음";

type ReplySink = Arc<dyn Fn(A2UiCardReply) + Send + Sync>;

pub(crate) struct ComposedCardSpec<'a> {
    pub card: &'a Arc<A2UiComposedCard>,
    pub block_id: &'a str,
    pub scope_key: &'a str,
    pub is_open: bool,
    pub is_submitted: bool,
    pub submitted_values: Option<&'a serde_json::Value>,
}

pub(crate) fn render_refusal_card(palette: &ThemePalette) -> Div {
    div()
        .w_full()
        .px(px(space::S3U))
        .py(px(space::S2U))
        .rounded(px(radius::MD))
        .bg(rgb(palette.sunk))
        .text_size(px(type_scale::UI))
        .line_height(px(type_scale::LH_UI))
        .text_color(rgb(palette.fg3))
        .child(A2UI_REFUSAL_LINE)
}

pub(crate) fn render_text_only_card(text: &str, palette: &ThemePalette) -> Div {
    let mut body = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(space::S1U))
        .text_size(px(type_scale::BODY))
        .line_height(px(type_scale::LH_BODY))
        .text_color(rgb(palette.fg));
    for line in text.lines() {
        body = body.child(div().w_full().child(line.to_string()));
    }
    body
}

pub(crate) fn render_unstored_card(source: &str, palette: &ThemePalette) -> Div {
    match A2UiCardView::words_from_source(source) {
        A2UiCardView::TextOnly(text) => render_text_only_card(&text, palette),
        A2UiCardView::Composed(_) | A2UiCardView::Refused => render_refusal_card(palette),
    }
}

fn reply_sink(spec: &ComposedCardSpec<'_>, ctx: &GenUiRenderContext<'_>) -> Option<ReplySink> {
    if !spec.is_open {
        return None;
    }
    let block_id = spec.block_id.to_string();
    if let Some(typed) = ctx.on_submit_typed.clone() {
        return Some(Arc::new(move |reply: A2UiCardReply| {
            typed(block_id.clone(), serde_json::json!(reply.values));
        }));
    }
    let send_text = ctx.callbacks.on_select_choice.clone()?;
    Some(Arc::new(move |reply: A2UiCardReply| {
        send_text(block_id.clone(), reply.text);
    }))
}

pub(crate) fn render_composed_card(
    spec: ComposedCardSpec<'_>,
    ctx: &GenUiRenderContext<'_>,
) -> Div {
    let mut drafts = get_form_draft_values(spec.scope_key, spec.block_id);
    if spec.is_submitted
        && let Some(values) = spec.submitted_values
    {
        let sent = spec.card.state(&drafts).submitted_drafts(values);
        drafts.extend(sent);
    }
    let state = spec.card.state(&drafts);
    if state.is_refused() {
        return render_refusal_card(ctx.palette);
    }
    let pages = spec.card.pages();
    let last = pages.len().saturating_sub(1);
    let current = drafts
        .get(PAGE_KEY)
        .and_then(|raw| raw.parse::<usize>().ok())
        .unwrap_or(0)
        .min(last);
    let page = pages.get(current).map(Vec::as_slice).unwrap_or_default();
    let fold = (current == 0).then(|| state.fold(page)).flatten();
    let fold_open = drafts.get(FOLD_KEY).is_some_and(|flag| flag == FOLD_OPEN);
    let sink = reply_sink(&spec, ctx);
    let view = CardView {
        spec: &spec,
        ctx,
        state: &state,
        sink,
        is_last: current == last,
    };

    let mut body = column(space::S3U);
    match &fold {
        Some(fold) => {
            body = view.append(body, &page[..fold.head]);
            body = body.child(view.fold_toggle(&fold.summary, fold_open));
            if fold_open {
                body = view.append(body, &page[fold.head..fold.end]);
            }
            body = view.append(body, &page[fold.end..]);
        }
        None => body = view.append(body, page),
    }
    if last > 0 {
        body = body.child(view.page_row(current, last));
    }
    if let Some(note) = view.footer_note() {
        body = body.child(caption(note, ctx.palette));
    }
    body
}

fn column(gap: f32) -> Div {
    div().w_full().flex().flex_col().gap(px(gap))
}

fn caption(text: impl Into<SharedString>, palette: &ThemePalette) -> Div {
    div()
        .text_size(px(type_scale::XS2))
        .line_height(px(type_scale::LH_XS2))
        .text_color(rgb(palette.fg3))
        .child(text.into())
}

fn filling(text: Div) -> Div {
    text.flex_1().min_w_0()
}

fn fits_one_line(text: &str) -> bool {
    !text.contains('\n') && text.chars().count() <= ONE_LINE_CHARS
}

fn body_text(text: impl Into<SharedString>, color: u32) -> Div {
    div()
        .text_size(px(type_scale::UI))
        .line_height(px(type_scale::LH_UI))
        .text_color(rgb(color))
        .child(text.into())
}

fn bordered_row(palette: &ThemePalette, active: bool) -> Div {
    div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(space::S2U))
        .px(px(space::S2_5U))
        .py(px(space::S2U))
        .rounded(px(radius::MD))
        .border(px(border::HAIRLINE))
        .border_color(rgba(if active { palette.line2 } else { palette.line }))
        .bg(rgb(if active { palette.s2 } else { palette.s1 }))
}

fn icon_name(name: &str) -> Option<IconName> {
    Some(match name {
        "search" => IconName::Search,
        "close" => IconName::Close,
        "plus" => IconName::Plus,
        "check" => IconName::Check,
        "download" => IconName::Download,
        "shield" | "lock" => IconName::Shield,
        "terminal" => IconName::Terminal,
        "files" => IconName::File,
        "play" => IconName::Play,
        "warn" => IconName::Alert,
        "think" => IconName::Sparkles,
        _ => return None,
    })
}

struct CardView<'a> {
    spec: &'a ComposedCardSpec<'a>,
    ctx: &'a GenUiRenderContext<'a>,
    state: &'a A2UiCardState<'a>,
    sink: Option<ReplySink>,
    is_last: bool,
}

impl CardView<'_> {
    fn palette(&self) -> &ThemePalette {
        self.ctx.palette
    }

    fn key(&self, part: &str, id: &str) -> String {
        format!("genui-card-{part}:{}:{id}", self.spec.block_id)
    }

    fn observed(&self, element: Div, key: String) -> Div {
        element.when_some(self.ctx.layout_probe.clone(), |element, probe| {
            element.on_children_prepainted(move |children, _, _| {
                if let Some(bounds) = children.iter().copied().reduce(|a, b| a.union(&b))
                    && let Ok(mut map) = probe.lock()
                {
                    map.insert(key.clone(), bounds);
                }
            })
        })
    }

    fn pressable(&self, element: Div, key: String, action: GenUiClickAction) -> Div {
        if let Some(probe) = &self.ctx.click_probe
            && let Ok(mut map) = probe.lock()
        {
            map.insert(key.clone(), Arc::clone(&action));
        }
        self.observed(element, key)
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, move |_, window, cx| action(window, cx))
    }

    fn small_button(&self, label: &'static str) -> Div {
        let palette = self.palette();
        div()
            .flex_shrink_0()
            .min_w(px(component_size::CONTROL_SM))
            .h(px(component_size::CONTROL_SM))
            .px(px(space::S2U))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(radius::MD))
            .border(px(border::HAIRLINE))
            .border_color(rgba(palette.line2))
            .bg(rgb(palette.s2))
            .child(caption(label, palette).text_color(rgb(palette.fg2)))
    }

    fn store(&self, key: &str, value: String) -> GenUiClickAction {
        let scope = self.spec.scope_key.to_string();
        let block = self.spec.block_id.to_string();
        let key = key.to_string();
        Arc::new(move |window, _| {
            set_form_draft_field(&scope, &block, &key, &value);
            window.refresh();
        })
    }

    fn append(&self, body: Div, nodes: &[&A2UiComponentNode]) -> Div {
        body.children(nodes.iter().filter_map(|node| self.node(node, 0)))
    }

    fn children(&self, node: &A2UiComponentNode, depth: usize) -> Vec<AnyElement> {
        self.state
            .visible_children(node, depth)
            .into_iter()
            .filter_map(|child| self.node(child, depth + 1))
            .collect()
    }

    fn row(&self, node: &A2UiComponentNode, depth: usize) -> Div {
        let children = self.state.visible_children(node, depth);
        render_wrap_row()
            .min_w_0()
            .children(children.into_iter().filter_map(|child| {
                if child.component != "Text" {
                    return self.node(child, depth + 1);
                }
                let text = self.text(child);
                let text = if fits_one_line(&self.state.prop_text(child, "text")) {
                    text.flex_shrink_0().whitespace_nowrap()
                } else {
                    text.flex_1().min_w(px(genui::PROPOSAL_TITLE_MIN_WIDTH_PX))
                };
                Some(text.into_any_element())
            }))
    }

    fn node(&self, node: &A2UiComponentNode, depth: usize) -> Option<AnyElement> {
        let palette = self.palette();
        let element = match node.component.as_str() {
            "Card" => column(space::S2U)
                .p(px(space::S2_5U))
                .rounded(px(radius::MD))
                .border(px(border::HAIRLINE))
                .border_color(rgba(palette.line))
                .children(self.children(node, depth)),
            "Column" => column(space::S2U)
                .flex_1()
                .min_w_0()
                .children(self.children(node, depth)),
            "Row" => self.row(node, depth),
            "List" if self.state.prop_text(node, "direction") == "horizontal" => {
                self.row(node, depth)
            }
            "List" => column(space::S1_5U).children(self.children(node, depth)),
            "Text" => self.text(node),
            "Divider" if self.state.prop_text(node, "axis") == "vertical" => div()
                .flex_shrink_0()
                .w(px(border::HAIRLINE))
                .h(px(component_size::ICON_MD))
                .bg(rgba(palette.line)),
            "Divider" => div()
                .w_full()
                .h(px(border::HAIRLINE))
                .bg(rgba(palette.line)),
            "Icon" => match icon_name(&self.state.prop_text(node, "name")) {
                Some(icon) => div().flex_shrink_0().child(icon_svg(
                    icon,
                    component_size::ICON_SM,
                    rgb(palette.fg3).into(),
                )),
                None => body_text("•", palette.fg3).flex_shrink_0(),
            },
            "ProgressBar" => self.progress(node),
            "TextField" | "DateTimeInput" => self.text_field(node),
            "CheckBox" => self.check_box(node),
            "Slider" => self.slider(node),
            "ChoicePicker" => self.picker(node),
            "Button" => self.button(node),
            "Code" => self.code(node),
            "Markdown" => div()
                .w_full()
                .rounded(px(radius::MD))
                .overflow_hidden()
                .child(render_markdown_preview_lines(
                    &self.state.source_text(node),
                    palette,
                )),
            "Breakdown" => self.breakdown(node, depth),
            name => self.media(node, A2UiMediaKind::from_component(name)?),
        };
        Some(element.into_any_element())
    }

    fn text(&self, node: &A2UiComponentNode) -> Div {
        let palette = self.palette();
        let text = self.state.prop_text(node, "text");
        match self.state.prop_text(node, "variant").as_str() {
            "h1" | "h2" => body_text(text, palette.fg)
                .text_size(px(type_scale::BODY))
                .line_height(px(type_scale::LH_BODY))
                .font_weight(FontWeight::SEMIBOLD),
            "h3" | "h4" | "h5" | "bold" => {
                body_text(text, palette.fg).font_weight(FontWeight::MEDIUM)
            }
            "caption" => caption(text, palette),
            _ => body_text(text, palette.fg2),
        }
    }

    fn code(&self, node: &A2UiComponentNode) -> Div {
        let palette = self.palette();
        let language = self.state.prop_text(node, "language");
        column(space::S1U)
            .px(px(space::S2_5U))
            .py(px(space::S2U))
            .rounded(px(radius::MD))
            .bg(rgb(palette.sunk))
            .when(!language.is_empty(), |block| {
                block.child(caption(language, palette))
            })
            .child(
                body_text(self.state.source_text(node), palette.fg2)
                    .w_full()
                    .font_family(MONO_FONT_FAMILY),
            )
    }

    fn breakdown(&self, node: &A2UiComponentNode, depth: usize) -> Div {
        let palette = self.palette();
        let (rows, total) = self.state.breakdown(node);
        if rows.is_empty() {
            return column(space::S2U).children(self.children(node, depth));
        }
        let line = |label: String, amount: String, color: u32| {
            render_row_between()
                .gap(px(space::S2U))
                .child(filling(body_text(label, color)))
                .child(body_text(amount, color).flex_shrink_0().whitespace_nowrap())
        };
        column(space::S2U)
            .children(rows.into_iter().map(|row| {
                column(space::S1U)
                    .child(line(row.label, row.amount, palette.fg2))
                    .child(self.bar(row.share as f32))
            }))
            .children(total.map(|(label, amount)| {
                line(label, amount, palette.fg).font_weight(FontWeight::MEDIUM)
            }))
    }

    fn progress(&self, node: &A2UiComponentNode) -> Div {
        let palette = self.palette();
        let percent = self.state.percent(node);
        column(space::S1U)
            .child(
                render_row_between()
                    .gap(px(space::S2U))
                    .child(filling(caption(
                        self.state.prop_text(node, "label"),
                        palette,
                    )))
                    .child(caption(format!("{percent}%"), palette).flex_shrink_0()),
            )
            .child(self.bar(f32::from(percent) / 100.0))
    }

    fn bar(&self, share: f32) -> Div {
        let palette = self.palette();
        div()
            .w_full()
            .h(px(nara_layout::PROGRESS_BAR_HEIGHT_PX))
            .rounded_full()
            .overflow_hidden()
            .bg(rgb(palette.s3))
            .child(
                div()
                    .h_full()
                    .w(relative(share))
                    .rounded_full()
                    .bg(rgb(palette.fg3)),
            )
    }

    fn media(&self, node: &A2UiComponentNode, kind: A2UiMediaKind) -> Div {
        let palette = self.palette();
        let (name, url) = self.state.media(node, kind);
        let icon = match kind {
            A2UiMediaKind::Image => IconName::File,
            A2UiMediaKind::Video | A2UiMediaKind::Audio => IconName::Play,
        };
        let suffix = if url.is_some() {
            format!("{} · 열기", kind.word())
        } else {
            kind.word().to_string()
        };
        let row = bordered_row(palette, false)
            .child(icon_svg(
                icon,
                component_size::ICON_SM,
                rgb(palette.fg3).into(),
            ))
            .child(filling(body_text(name, palette.fg2)).truncate())
            .child(caption(suffix, palette).flex_shrink_0());
        match url {
            Some(url) => self.pressable(
                row,
                self.key("media", &node.id),
                Arc::new(move |_, cx| cx.open_url(&url)),
            ),
            None => row,
        }
    }

    fn labeled(&self, node: &A2UiComponentNode, input: impl IntoElement) -> Div {
        let palette = self.palette();
        let label = self.state.prop_text(node, "label");
        let mut field = column(space::S1U);
        if !label.is_empty() {
            field = field.child(caption(label, palette));
        }
        self.with_errors(field.child(input), node)
    }

    fn with_errors(&self, field: Div, node: &A2UiComponentNode) -> Div {
        if self.sink.is_none() {
            return field;
        }
        let palette = self.palette();
        field.children(
            self.state
                .input_errors(node)
                .into_iter()
                .map(|message| caption(message, palette).text_color(rgb(palette.failed))),
        )
    }

    fn text_field(&self, node: &A2UiComponentNode) -> Div {
        let value = self.state.value_text(node);
        if self.sink.is_none() {
            let palette = self.palette();
            let (shown, color) = if value.trim().is_empty() {
                (EMPTY_VALUE.to_string(), palette.fg4)
            } else {
                (value, palette.fg)
            };
            return self.labeled(
                node,
                bordered_row(palette, false)
                    .min_h(px(genui::FORM_FIELD_MIN_HEIGHT_PX))
                    .child(filling(body_text(shown, color))),
            );
        }
        let placeholder = match (
            self.state.prop_text(node, "placeholder"),
            node.component.as_str(),
        ) {
            (text, "DateTimeInput") if text.is_empty() => match self.state.date_parts(node) {
                (true, true) => "2026-12-30 14:30".to_string(),
                (false, true) => "14:30".to_string(),
                _ => "2026-12-30".to_string(),
            },
            (text, _) => text,
        };
        let input = render_card_text_field(
            CardTextField {
                scope_key: self.spec.scope_key,
                block_id: self.spec.block_id,
                node_id: &node.id,
                field_key: A2UiComposedCard::draft_key(node),
                value,
                placeholder,
            },
            self.ctx,
        );
        self.labeled(node, input)
    }

    fn mark(&self, active: bool, round: bool) -> Div {
        let palette = self.palette();
        let (bg, fg) = primary_action_style(palette, true);
        div()
            .flex_shrink_0()
            .size(px(component_size::ICON_MD))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(if round { radius::PILL } else { radius::XS }))
            .border(px(border::HAIRLINE))
            .border_color(rgba(palette.line2))
            .when(active, |mark| {
                mark.bg(bg)
                    .child(icon_svg(IconName::Check, space::S2_5U, fg.into()))
            })
    }

    fn check_box(&self, node: &A2UiComponentNode) -> Div {
        let palette = self.palette();
        let checked = self.state.is_checked(node);
        let row = bordered_row(palette, checked)
            .child(self.mark(checked, false))
            .child(filling(body_text(
                self.state.prop_text(node, "label"),
                palette.fg,
            )));
        let row = if self.sink.is_some() {
            self.pressable(
                row,
                self.key("check", &node.id),
                self.store(A2UiComposedCard::draft_key(node), (!checked).to_string()),
            )
        } else {
            row
        };
        self.with_errors(column(space::S1U).child(row), node)
    }

    fn slider(&self, node: &A2UiComponentNode) -> Div {
        let palette = self.palette();
        let (value, min, max, _) = self.state.slider(node);
        let share = ((value - min) / (max - min)) as f32;
        let mut row = div().w_full().flex().items_center().gap(px(space::S2U));
        let track = div().flex_1().min_w_0().child(self.bar(share));
        row = if self.sink.is_some() {
            row.child(self.slide_button(node, "−", -1.0))
                .child(track)
                .child(self.slide_button(node, "+", 1.0))
        } else {
            row.child(track)
        };
        let field = column(space::S1U)
            .child(
                render_row_between()
                    .gap(px(space::S2U))
                    .child(filling(caption(
                        self.state.prop_text(node, "label"),
                        palette,
                    )))
                    .child(caption(self.state.slide(node, 0.0), palette).flex_shrink_0()),
            )
            .child(row);
        self.with_errors(field, node)
    }

    fn slide_button(&self, node: &A2UiComponentNode, sign: &'static str, steps: f64) -> Div {
        let key = self.key("slide", &format!("{}:{steps}", node.id));
        let next = self.state.slide(node, steps);
        self.pressable(
            self.small_button(sign),
            key,
            self.store(A2UiComposedCard::draft_key(node), next),
        )
    }

    fn picker(&self, node: &A2UiComponentNode) -> Div {
        let palette = self.palette();
        let picked = self.state.picked(node);
        let round = !self.state.is_multiple(node);
        let mut list = column(space::S1_5U);
        for (id, label) in self.state.options(node) {
            let active = picked.contains(&id);
            let row = bordered_row(palette, active)
                .child(self.mark(active, round))
                .child(filling(body_text(label, palette.fg)));
            list = list.child(if self.sink.is_some() {
                self.pressable(
                    row,
                    self.key("pick", &format!("{}:{id}", node.id)),
                    self.store(
                        A2UiComposedCard::draft_key(node),
                        self.state.pick(node, &id),
                    ),
                )
            } else {
                row
            });
        }
        self.labeled(node, list)
    }

    fn button(&self, node: &A2UiComponentNode) -> Div {
        let palette = self.palette();
        let state = self.state.button(node);
        let sink = self.sink.clone().filter(|_| state.enabled && self.is_last);
        let leads = self
            .spec
            .card
            .reachable()
            .into_iter()
            .find(|other| other.component == "Button")
            .is_some_and(|first| first.id == node.id);
        let (bg, fg) = if leads || sink.is_none() {
            primary_action_style(palette, sink.is_some())
        } else {
            (rgb(palette.s2), rgb(palette.fg2))
        };
        let wide_face = !fits_one_line(&state.label);
        let wide = wide_face || !state.messages.iter().all(|text| fits_one_line(text));
        let face = div()
            .when(wide_face, |face| face.w_full())
            .min_h(px(component_size::CONTROL_MD))
            .px(px(space::S3U))
            .py(px(space::S1_5U))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(radius::MD))
            .bg(bg)
            .child(
                div()
                    .map(|label| match wide_face {
                        true => filling(label).text_center(),
                        false => label.flex_shrink_0().whitespace_nowrap(),
                    })
                    .text_size(px(type_scale::UI))
                    .line_height(px(type_scale::LH_UI))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(fg)
                    .child(state.label),
            );
        let face = match sink {
            Some(sink) => {
                let card = Arc::clone(self.spec.card);
                let scope = self.spec.scope_key.to_string();
                let block = self.spec.block_id.to_string();
                let node_id = node.id.clone();
                self.pressable(
                    face,
                    self.key("submit", &node.id),
                    Arc::new(move |window, _| {
                        let drafts = get_form_draft_values(&scope, &block);
                        let latest = card.state(&drafts);
                        if let Some(reply) = card.node(&node_id).and_then(|node| latest.reply(node))
                        {
                            sink(reply);
                        }
                        window.refresh();
                    }),
                )
            }
            None => face,
        };
        div()
            .flex_shrink_0()
            .when(wide, |column| column.w_full())
            .flex()
            .flex_col()
            .items_start()
            .gap(px(space::S1U))
            .children(state.messages.into_iter().map(|message| {
                caption(message, palette).map(|text| match wide {
                    true => text.w_full(),
                    false => text.whitespace_nowrap(),
                })
            }))
            .child(face)
    }

    fn fold_toggle(&self, summary: &str, open: bool) -> Div {
        let palette = self.palette();
        let (icon, label, next) = if open {
            (IconName::ChevronDown, "설명 접기".to_string(), "")
        } else {
            (IconName::ChevronRight, summary.to_string(), FOLD_OPEN)
        };
        self.pressable(
            div()
                .flex()
                .items_center()
                .gap(px(space::S1U))
                .py(px(space::S1U))
                .child(icon_svg(
                    icon,
                    component_size::ICON_SM,
                    rgb(palette.fg3).into(),
                ))
                .child(filling(caption(label, palette))),
            self.key("fold", "toggle"),
            self.store(FOLD_KEY, next.to_string()),
        )
    }

    fn page_row(&self, current: usize, last: usize) -> Div {
        let palette = self.palette();
        let side = |label: &'static str, id: &'static str, target: Option<usize>| {
            let key = self.key("page", id);
            let face = self.small_button(label);
            match target {
                Some(page) => self.pressable(face, key, self.store(PAGE_KEY, page.to_string())),
                None => face.opacity(opacity::DISABLED),
            }
        };
        render_row_between()
            .gap(px(space::S2U))
            .child(side("이전", "back", current.checked_sub(1)))
            .child(self.observed(
                div().child(caption(format!("{}/{}", current + 1, last + 1), palette)),
                self.key("page", "count"),
            ))
            .child(side(
                "다음",
                "next",
                (current < last).then_some(current + 1),
            ))
    }

    fn footer_note(&self) -> Option<String> {
        if !self.spec.card.asks() {
            return None;
        }
        if self.sink.is_none() {
            return Some(
                match (self.spec.is_submitted, self.ctx.banner_override) {
                    (true, Some(_)) => SENT_NOTICE,
                    (true, None) => SUBMITTED_NOTICE,
                    (false, _) => READONLY_NOTICE,
                }
                .to_string(),
            );
        }
        let missing: Vec<String> = self
            .state
            .unanswered()
            .into_iter()
            .map(|node| self.state.prop_text(node, "label"))
            .filter(|label| !label.is_empty())
            .collect();
        (self.is_last && !missing.is_empty())
            .then(|| format!("{MISSING_PREFIX}: {}", missing.join(", ")))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    use desk_protocol::{A2UiCardView, GenUiBlock};
    use serde_json::Value;

    use super::*;
    use crate::genui_view::{
        GenUiCallbacks, GenUiClickProbe, GenUiResolvedView, clear_form_draft_values,
        render_genui_block, resolve_genui_view,
    };

    const GOLDEN: &str =
        include_str!("../../../../../design/fixtures/a2ui_v1_composable_golden.json");
    const SCOPE: &str = "a2ui-golden";

    fn block(case: &Value) -> GenUiBlock {
        GenUiBlock {
            block_id: case["id"].as_str().expect("id").to_string(),
            status: "open".to_string(),
            card: Some(A2UiCardView::from_source(
                case["express"].as_str().expect("express"),
            )),
            ..GenUiBlock::default()
        }
    }

    fn is_browsing(key: &str) -> bool {
        ["page", "fold", "media"]
            .iter()
            .any(|part| key.starts_with(&format!("genui-card-{part}:")))
    }

    fn click_keys(block: &GenUiBlock, callbacks: &GenUiCallbacks) -> Vec<String> {
        let probe: GenUiClickProbe = Arc::new(Mutex::new(BTreeMap::new()));
        let mut ctx = GenUiRenderContext::new("Nara", &crate::theme::DARK_PALETTE, callbacks);
        ctx.scope_key = Some(SCOPE);
        ctx.click_probe = Some(Arc::clone(&probe));
        let _ = render_genui_block(block, &ctx);
        probe.lock().expect("probe").keys().cloned().collect()
    }

    #[test]
    fn a2ui_golden_cards_offer_actions_only_when_composed_and_answerable() {
        let golden: Value = serde_json::from_str(GOLDEN).expect("golden fixture");
        let list = |key: &str| golden[key].as_array().expect("list").clone();
        let answerable = GenUiCallbacks {
            on_select_choice: Some(Arc::new(|_, _| {})),
            ..GenUiCallbacks::default()
        };
        let read_only = GenUiCallbacks::default();

        assert_eq!(list("composableCards").len(), 30);
        for case in list("composableCards") {
            let block = block(&case);
            let GenUiResolvedView::Composed { card } = resolve_genui_view(&block) else {
                panic!("{} must stay a composed card", case["id"]);
            };
            let mut keys = Vec::new();
            for page in 0..card.pages().len() {
                set_form_draft_field(SCOPE, &block.block_id, PAGE_KEY, &page.to_string());
                let offered = click_keys(&block, &answerable);
                assert!(
                    page + 1 == card.pages().len()
                        || !offered
                            .iter()
                            .any(|key| key.starts_with("genui-card-submit:")),
                    "{} sends before the last page",
                    case["id"]
                );
                keys.extend(offered);
                assert!(
                    click_keys(&block, &read_only)
                        .iter()
                        .all(|key| is_browsing(key)),
                    "{} answers while read-only",
                    case["id"]
                );
            }
            clear_form_draft_values(SCOPE, &block.block_id);
            assert_eq!(
                card.asks(),
                keys.iter().any(|key| !is_browsing(key)),
                "{}: {keys:?}",
                case["id"]
            );
        }
        for case in list("refusedCards") {
            let block = block(&case);
            assert!(
                matches!(resolve_genui_view(&block), GenUiResolvedView::Refused),
                "{}",
                case["id"]
            );
            assert!(click_keys(&block, &answerable).is_empty(), "{}", case["id"]);
        }
        for case in [list("unknownComponentCards"), list("malformedCards")].concat() {
            let block = block(&case);
            let GenUiResolvedView::TextOnly { text } = resolve_genui_view(&block) else {
                panic!("{} must keep its words", case["id"]);
            };
            let wanted = case["expectedTextContains"].as_str().expect("text");
            assert!(text.contains(wanted), "{}: {text}", case["id"]);
            assert!(click_keys(&block, &answerable).is_empty(), "{}", case["id"]);
        }
    }
}
