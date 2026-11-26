use std::sync::Arc;

use desk_protocol::{
    DiffChange, DiffLineKind as ProtoLineKind, DiffResult, DiffTurn, VirtualDiffRow, flatten_diff,
};
use gpui::{
    App, Context, FocusHandle, Focusable, FontWeight, InteractiveElement, IntoElement,
    ParentElement, Rgba, ScrollStrategy, Styled, UniformListScrollHandle, Window, div, prelude::*,
    px, rgb, rgba, uniform_list,
};

use crate::theme::{ThemeMode, ThemePalette, danger_pill_colors, panel_border, primary_action_style};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffScopeChoice {
    Session,
    Uncommitted,
    Turn,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffFileEntry {
    pub path: String,
    pub previous_path: Option<String>,
    pub change: DiffChange,
    pub additions: u64,
    pub deletions: u64,
    pub binary: bool,
    pub first_row_index: usize,
}

pub type DiffReloadHandler = Arc<dyn Fn(DiffScopeChoice, Option<String>) + Send + Sync>;

pub struct DiffPane {
    pub focus_handle: FocusHandle,
    pub theme_mode: ThemeMode,
    pub session_id: Option<String>,
    pub displayed_session_id: Option<String>,
    pub scope: DiffScopeChoice,
    pub selected_turn_id: Option<String>,
    pub turns: Vec<DiffTurn>,
    pub files: Vec<DiffFileEntry>,
    pub rows: Vec<VirtualDiffRow>,
    pub line_count: usize,
    pub loading: bool,
    pub error_message: Option<String>,
    pub selected_file_index: usize,
    files_scroll: UniformListScrollHandle,
    lines_scroll: UniformListScrollHandle,
    on_reload: DiffReloadHandler,
}

impl DiffPane {
    pub fn new(
        cx: &mut Context<Self>,
        initial_scope: DiffScopeChoice,
        on_reload: DiffReloadHandler,
    ) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            theme_mode: ThemeMode::Dark,
            session_id: None,
            displayed_session_id: None,
            scope: initial_scope,
            selected_turn_id: None,
            turns: Vec::new(),
            files: Vec::new(),
            rows: Vec::new(),
            line_count: 0,
            loading: false,
            error_message: None,
            selected_file_index: 0,
            files_scroll: UniformListScrollHandle::new(),
            lines_scroll: UniformListScrollHandle::new(),
            on_reload,
        }
    }

    pub fn begin_session_load(&mut self, sid: &str) {
        let changed = self.session_id.as_deref() != Some(sid);
        self.session_id = Some(sid.to_string());
        if changed {
            self.displayed_session_id = None;
            self.files.clear();
            self.rows.clear();
            self.turns.clear();
            self.line_count = 0;
            self.selected_file_index = 0;
            self.selected_turn_id = None;
        }
        self.loading = true;
        self.error_message = None;
    }

    pub fn apply_result(&mut self, sid: String, result: DiffResult) {
        let rows = flatten_diff(&result);
        let mut first_row_by_file = vec![0usize; result.files.len()];
        let mut diff_lines = 0usize;
        for (row_ix, row) in rows.iter().enumerate() {
            match row {
                VirtualDiffRow::FileHeader { file_index, .. } => {
                    if let Some(slot) = first_row_by_file.get_mut(*file_index) {
                        *slot = row_ix;
                    }
                }
                VirtualDiffRow::Line { .. } => {
                    diff_lines += 1;
                }
                _ => {}
            }
        }

        self.files = result
            .files
            .into_iter()
            .enumerate()
            .map(|(ix, f)| DiffFileEntry {
                path: f.path,
                previous_path: f.previous_path,
                change: f.change,
                additions: f.additions,
                deletions: f.deletions,
                binary: f.binary,
                first_row_index: first_row_by_file.get(ix).copied().unwrap_or(0),
            })
            .collect();
        self.turns = result.turns;
        self.rows = rows;
        self.line_count = diff_lines;
        self.displayed_session_id = Some(sid);
        self.selected_file_index = 0;
        self.loading = false;
        self.error_message = None;
    }

    pub fn select_file(&mut self, file_ix: usize, cx: &mut Context<Self>) {
        self.selected_file_index = file_ix;
        if let Some(file) = self.files.get(file_ix) {
            self.lines_scroll
                .scroll_to_item_strict(file.first_row_index, ScrollStrategy::Top);
        }
        cx.notify();
    }

    pub fn total_stats(&self) -> (u64, u64) {
        self.files
            .iter()
            .fold((0, 0), |(a, d), f| (a + f.additions, d + f.deletions))
    }

    fn switch_scope(
        &mut self,
        scope: DiffScopeChoice,
        turn_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.scope = scope;
        self.selected_turn_id = turn_id.clone();
        self.loading = true;
        self.error_message = None;
        (self.on_reload)(scope, turn_id);
        cx.notify();
    }
}

impl Focusable for DiffPane {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

fn change_badge(change: DiffChange) -> &'static str {
    match change {
        DiffChange::Add => "A",
        DiffChange::Modify => "M",
        DiffChange::Delete => "D",
        DiffChange::Rename => "R",
    }
}

fn change_tone_hex(change: DiffChange, palette: &'static ThemePalette) -> u32 {
    match change {
        DiffChange::Add => palette.diff_add,
        DiffChange::Modify => palette.running,
        DiffChange::Delete => palette.diff_del,
        DiffChange::Rename => palette.merged,
    }
}

impl Render for DiffPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_focused = self.focus_handle.is_focused(window);
        let palette = ThemePalette::for_mode(self.theme_mode);
        let (total_add, total_del) = self.total_stats();
        let file_count = self.files.len();
        let row_count = self.rows.len();
        let diff_line_count = self.line_count;
        let selected_file = self.selected_file_index;
        let (active_bg, active_fg) = primary_action_style(palette, true);
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);

        let scope_btn = |id: &'static str,
                         label: &'static str,
                         active: bool,
                         target_scope: DiffScopeChoice,
                         turn_id: Option<String>| {
            div()
                .id(id)
                .px_2p5()
                .py_0p5()
                .rounded_full()
                .cursor_pointer()
                .font_weight(FontWeight::SEMIBOLD)
                .bg(if active { active_bg } else { rgb(palette.s2) })
                .border_1()
                .border_color(rgba(palette.line))
                .text_color(if active { active_fg } else { rgb(palette.fg2) })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.switch_scope(target_scope, turn_id.clone(), cx);
                }))
                .child(label)
        };

        let mut header = div()
            .flex()
            .flex_col()
            .gap_1p5()
            .px_3()
            .py_2()
            .bg(rgb(palette.s1))
            .border_b_1()
            .border_color(rgba(palette.line))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_xs()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(format!(
                                        "Diff · {file_count} files · {diff_line_count} lines"
                                    )),
                            )
                            .child(
                                div()
                                    .px_1p5()
                                    .rounded_full()
                                    .bg(rgba(palette.diff_add_bg))
                                    .font_family("Menlo")
                                    .text_color(rgb(palette.diff_add))
                                    .child(format!("+{total_add}")),
                            )
                            .child(
                                div()
                                    .px_1p5()
                                    .rounded_full()
                                    .bg(rgba(palette.diff_del_bg))
                                    .font_family("Menlo")
                                    .text_color(rgb(palette.diff_del))
                                    .child(format!("−{total_del}")),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(scope_btn(
                                "scope-session",
                                "Session",
                                self.scope == DiffScopeChoice::Session,
                                DiffScopeChoice::Session,
                                None,
                            ))
                            .child(scope_btn(
                                "scope-uncommitted",
                                "Uncommitted",
                                self.scope == DiffScopeChoice::Uncommitted,
                                DiffScopeChoice::Uncommitted,
                                None,
                            )),
                    ),
            );

        if !self.turns.is_empty() {
            let mut turn_bar = div().flex().items_center().gap_1().overflow_hidden().text_xs();
            for turn in &self.turns {
                let tid = turn.id.clone();
                let active = self.scope == DiffScopeChoice::Turn
                    && self.selected_turn_id.as_deref() == Some(tid.as_str());
                turn_bar = turn_bar.child(
                    div()
                        .id(("diff-turn", turn.index as usize))
                        .px_2()
                        .py_0p5()
                        .rounded_full()
                        .cursor_pointer()
                        .bg(if active { active_bg } else { rgb(palette.s2) })
                        .border_1()
                        .border_color(rgba(palette.line))
                        .text_color(if active { active_fg } else { rgb(palette.fg3) })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.switch_scope(DiffScopeChoice::Turn, Some(tid.clone()), cx);
                        }))
                        .child(turn.label.clone()),
                );
            }
            header = header.child(turn_bar);
        }

        let mut root = div()
            .id("diff-pane")
            .track_focus(&self.focus_handle)
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.focus_handle.focus(window);
                    cx.notify();
                }),
            )
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(palette.sunk))
            .border_1()
            .border_color(panel_border(palette, is_focused))
            .child(header);

        if let Some(err) = &self.error_message {
            root = root.child(
                div()
                    .px_3()
                    .py_1p5()
                    .bg(danger_bg)
                    .border_b_1()
                    .border_color(danger_border)
                    .text_xs()
                    .text_color(danger_fg)
                    .child(err.clone()),
            );
        }

        if self.loading && row_count == 0 {
            return root.child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .text_color(rgb(palette.fg3))
                    .child("변경 내역 불러오는 중…"),
            );
        }

        if file_count == 0 {
            return root.child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .text_color(rgb(palette.fg3))
                    .child("변경된 파일이 없습니다"),
            );
        }

        root.child(
            div()
                .flex_1()
                .flex()
                .flex_col()
                .size_full()
                .overflow_hidden()
                .child(
                    div()
                        .h(px(140.0))
                        .border_b_1()
                        .border_color(rgba(palette.line))
                        .bg(rgb(palette.s1))
                        .child(
                            uniform_list(
                                "diff-files-list",
                                file_count,
                                cx.processor(move |this: &mut Self, range: std::ops::Range<usize>, _window, cx| {
                                    let mut items = Vec::with_capacity(range.len());
                                    for ix in range {
                                        let Some(file) = this.files.get(ix) else {
                                            continue;
                                        };
                                        let is_sel = ix == selected_file;
                                        let tone_hex = change_tone_hex(file.change, palette);
                                        items.push(
                                            div()
                                                .id(("diff-file", ix))
                                                .h(px(28.0))
                                                .overflow_hidden()
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .px_3()
                                                .border_b_1()
                                                .border_color(rgba(palette.line))
                                                .text_xs()
                                                .cursor_pointer()
                                                .bg(if is_sel {
                                                    rgb(palette.s2)
                                                } else {
                                                    rgb(palette.s1)
                                                })
                                                .on_click(cx.listener(move |pane, _, _, cx| {
                                                    pane.select_file(ix, cx);
                                                }))
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .flex()
                                                        .items_center()
                                                        .gap_1p5()
                                                        .overflow_hidden()
                                                        .child(
                                                            div()
                                                                .font_family("Menlo")
                                                                .font_weight(FontWeight::BOLD)
                                                                .text_color(rgb(tone_hex))
                                                                .child(change_badge(file.change)),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .overflow_hidden()
                                                                .whitespace_nowrap()
                                                                .text_color(rgb(palette.fg))
                                                                .child(file.path.clone()),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .gap_1p5()
                                                        .font_family("Menlo")
                                                        .child(
                                                            div()
                                                                .text_color(rgb(palette.diff_add))
                                                                .child(format!("+{}", file.additions)),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_color(rgb(palette.diff_del))
                                                                .child(format!("−{}", file.deletions)),
                                                        ),
                                                ),
                                        );
                                    }
                                    items
                                }),
                            )
                            .track_scroll(self.files_scroll.clone())
                            .size_full(),
                        ),
                )
                .child(
                    div().flex_1().size_full().child(
                        uniform_list(
                            "diff-lines-list",
                            row_count,
                            cx.processor(move |this: &mut Self, range: std::ops::Range<usize>, _window, _cx| {
                                let mut items = Vec::with_capacity(range.len());
                                for ix in range {
                                    let Some(row) = this.rows.get(ix) else {
                                        continue;
                                    };
                                    items.push(render_virtual_row(ix, row, palette));
                                }
                                items
                            }),
                        )
                        .track_scroll(self.lines_scroll.clone())
                        .size_full(),
                    ),
                ),
        )
    }
}

fn render_virtual_row(
    ix: usize,
    row: &VirtualDiffRow,
    palette: &'static ThemePalette,
) -> gpui::Stateful<gpui::Div> {
    match row {
        VirtualDiffRow::FileHeader {
            path,
            previous_path,
            change,
            additions,
            deletions,
            ..
        } => {
            let title = match previous_path {
                Some(prev) => format!("[{}] {prev} → {path}", change_badge(*change)),
                None => format!("[{}] {path}", change_badge(*change)),
            };
            div()
                .id(("diff-row", ix))
                .h(px(21.0))
                .overflow_hidden()
                .flex()
                .items_center()
                .justify_between()
                .px_2p5()
                .bg(rgb(palette.s2))
                .border_t_1()
                .border_b_1()
                .border_color(rgba(palette.line))
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .child(
                    div()
                        .flex_1()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .font_family("Menlo")
                        .text_color(rgb(palette.fg))
                        .child(title),
                )
                .child(
                    div()
                        .flex()
                        .gap_1p5()
                        .font_family("Menlo")
                        .child(div().text_color(rgb(palette.diff_add)).child(format!("+{additions}")))
                        .child(div().text_color(rgb(palette.diff_del)).child(format!("−{deletions}"))),
                )
        }
        VirtualDiffRow::BinaryNotice { path, .. } => div()
            .id(("diff-row", ix))
            .h(px(21.0))
            .overflow_hidden()
            .flex()
            .items_center()
            .px_3()
            .bg(rgb(palette.s1))
            .text_xs()
            .text_color(rgb(palette.fg3))
            .child(format!("Binary file: {path}")),
        VirtualDiffRow::HunkHeader { header, .. } => div()
            .id(("diff-row", ix))
            .h(px(21.0))
            .overflow_hidden()
            .flex()
            .items_center()
            .px_2p5()
            .bg(rgba(palette.diff_hunk_bg))
            .text_xs()
            .font_family("Menlo")
            .text_color(rgb(palette.running))
            .whitespace_nowrap()
            .child(header.clone()),
        VirtualDiffRow::Line {
            kind,
            old_line,
            new_line,
            content,
            ..
        } => {
            let (bg, fg, prefix): (Rgba, Rgba, &str) = match kind {
                ProtoLineKind::Addition => (rgba(palette.diff_add_bg), rgb(palette.diff_add), "+"),
                ProtoLineKind::Deletion => (rgba(palette.diff_del_bg), rgb(palette.diff_del), "−"),
                ProtoLineKind::NoNewlineMeta => (rgb(palette.s1), rgb(palette.fg3), "\\"),
                ProtoLineKind::Context => (rgb(palette.sunk), rgb(palette.fg2), " "),
            };
            let old_num = old_line
                .map(|n| format!("{n:>5}"))
                .unwrap_or_else(|| "     ".to_string());
            let new_num = new_line
                .map(|n| format!("{n:>5}"))
                .unwrap_or_else(|| "     ".to_string());

            div()
                .id(("diff-row", ix))
                .h(px(21.0))
                .overflow_hidden()
                .flex()
                .items_center()
                .gap_2()
                .px_2()
                .bg(bg)
                .text_xs()
                .font_family("Menlo")
                .child(div().text_color(rgb(palette.fg4)).child(old_num))
                .child(div().text_color(rgb(palette.fg4)).child(new_num))
                .child(
                    div()
                        .flex_1()
                        .text_color(fg)
                        .whitespace_nowrap()
                        .child(format!("{prefix}{content}")),
                )
        }
    }
}
