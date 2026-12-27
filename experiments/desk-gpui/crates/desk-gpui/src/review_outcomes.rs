use crate::icons::{IconName, icon_svg};
use crate::settings_code_review::chip_button;
use crate::theme::{StatusTone, ThemePalette, component_size, dim, space, status_pill, type_scale};
use crate::ui_components::nara::NaraDisplayLang;
use crate::ui_components::{
    build_room_hint_tooltip, render_muted_note_panel, render_raised_card_column,
    render_row_title_semibold, render_secondary_button, render_secondary_button_frame,
    render_section_stack, render_wrap_row, render_wrap_row_between,
};
use crate::{DeskApp, ProjectPicker, project_directory};
use chrono::{DateTime, Local, Utc};
use desk_ui_kit::lang_format;
use gpui::{Context, Div, FontWeight, Point, div, prelude::*, px, rgb};
use serde_json::Value;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Page {
    #[default]
    Overview,
    Candidates,
    Detail(usize),
    Editor,
    Models,
    Daily,
}

const TABS: [(Page, [&str; 2]); 5] = [
    (Page::Overview, ["평가", "Evaluation"]),
    (Page::Candidates, ["결함 후보", "Defect candidates"]),
    (Page::Editor, ["평가 세트", "Evaluation set"]),
    (Page::Models, ["모델 비교", "Model comparison"]),
    (Page::Daily, ["일일 집계", "Daily tally"]),
];

const VERDICTS: [(&str, [&str; 2]); 4] = [
    ("true_defect", ["실제 결함", "Real defect"]),
    ("false_positive", ["오탐", "False alarm"]),
    (
        "non_reviewable_escape",
        ["리뷰로 찾기 어려움", "Hard to find in review"],
    ),
    ("unclear", ["판단 보류", "Undecided"]),
];

#[derive(Default)]
enum Report {
    #[default]
    Empty,
    Loading,
    Missing,
    Forbidden,
    Unavailable,
    Failed,
    Ready(Value),
}

#[derive(Default)]
pub(super) struct ReviewOutcomes {
    connection: u64,
    project: Option<String>,
    workspace_project: Option<String>,
    sequence: u64,
    report: Report,
    page: Page,
}

impl ReviewOutcomes {
    fn sync_workspace<'a>(
        &mut self,
        connection: u64,
        workspace: Option<&str>,
        mut available: impl Iterator<Item = &'a str> + Clone,
    ) -> bool {
        let active = workspace.filter(|id| available.clone().any(|p| p == *id));
        if self.connection == connection
            && self.workspace_project.as_deref() == active
            && self
                .project
                .as_deref()
                .is_some_and(|id| available.clone().any(|p| p == id))
        {
            return false;
        }
        self.workspace_project = active.map(str::to_owned);
        let target = active.or_else(|| available.next());
        if self.connection == connection && self.project.as_deref() == target {
            return false;
        }
        self.select(connection, target.map(str::to_owned));
        true
    }

    fn select(&mut self, connection: u64, project: Option<String>) {
        self.sequence = self.sequence.wrapping_add(1);
        if self.connection != connection || self.project != project {
            self.page = Page::Overview;
        } else if matches!(self.page, Page::Detail(_)) {
            self.page = Page::Candidates;
        }
        self.connection = connection;
        self.report = if project.is_some() {
            Report::Loading
        } else {
            Report::Empty
        };
        self.project = project;
    }

    pub(super) fn accept(
        &mut self,
        connection: u64,
        project: &str,
        sequence: u64,
        result: Result<Value, Option<u16>>,
    ) -> bool {
        if self.connection != connection
            || self.project.as_deref() != Some(project)
            || self.sequence != sequence
            || !matches!(self.report, Report::Loading)
        {
            return false;
        }
        self.report = match result {
            Ok(value) if valid_report(&value) => Report::Ready(value),
            Err(Some(404)) => Report::Missing,
            Err(Some(403)) => Report::Forbidden,
            Err(Some(503)) => Report::Unavailable,
            _ => Report::Failed,
        };
        true
    }
}

fn count(field: &Value) -> Option<u64> {
    field.as_u64().filter(|n| *n <= 9_007_199_254_740_991)
}

fn valid_timestamp(field: &Value) -> bool {
    count(field).is_some_and(|at| at <= 8_640_000_000_000)
}

fn valid_hex(field: &Value, length: usize) -> bool {
    field
        .as_str()
        .is_some_and(|s| s.len() == length && s.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn nonempty(field: &Value) -> bool {
    field.as_str().is_some_and(|s| !s.trim().is_empty())
}

fn valid_ratio(pair: &Value) -> bool {
    match (
        count(&pair["numerator"]),
        count(&pair["denominator"]),
        pair.get("ratio"),
    ) {
        (Some(0), Some(0), Some(Value::Null)) => true,
        (Some(n), Some(d), Some(r)) if d > 0 && n <= d => r
            .as_f64()
            .is_some_and(|v| (0.0..=1.0).contains(&v) && (n as f64 / d as f64 - v).abs() < 1e-9),
        _ => false,
    }
}

fn valid_score(score: &Value) -> bool {
    count(&score["total_cases"]).is_some()
        && count(&score["excluded_from_recall_cases"]).is_some()
        && [
            "recall",
            "spot_recall",
            "clean_false_alarm_n3",
            "format_compliance",
        ]
        .iter()
        .all(|key| valid_ratio(&score[key]))
}

fn valid_model_scores(scores: &Value) -> bool {
    nonempty(&scores["project"])
        && valid_hex(&scores["seal"], 64)
        && scores["models"].as_object().is_some_and(|models| {
            models.values().all(|entry| {
                nonempty(&entry["provider"])
                    && nonempty(&entry["model"])
                    && valid_hex(&entry["run"], 64)
                    && valid_timestamp(&entry["at"])
                    && valid_score(&entry["score"])
            })
        })
}

fn valid_report(data: &Value) -> bool {
    valid_timestamp(&data["at"])
        && valid_hex(&data["head"], 40)
        && count(&data["stats"]["pending"]).is_some()
        && ["eligible", "direct", "upper"]
            .iter()
            .all(|field| total(&data["stats"], field).is_some())
        && VERDICTS
            .iter()
            .all(|&(key, _)| count(&data["feedback"][key]).is_some())
        && count(&data["needs_case"]).is_some()
        && count(&data["links_checked"]).is_some()
        && data
            .get("review_score")
            .is_some_and(|v| v.is_null() || valid_score(v))
        && data
            .get("model_scores")
            .is_some_and(|v| v.is_null() || valid_model_scores(v))
        && data["candidates"].as_array().is_some_and(|items| {
            items.len() <= 10
                && items.iter().all(|row| {
                    valid_hex(&row["origin"], 40)
                        && valid_hex(&row["fix"], 40)
                        && row["days"].as_f64().is_some_and(|days| days >= 0.0)
                        && row["via_inner_merge"].is_boolean()
                        && row.get("owner_verdict").is_some_and(|v| {
                            v.is_null() || VERDICTS.iter().any(|&(key, _)| v == key)
                        })
                })
        })
}

fn total(stats: &Value, key: &str) -> Option<u64> {
    count(&stats["small"][key])?.checked_add(count(&stats["large"][key])?)
}

fn short(value: &Value) -> String {
    value.as_str().unwrap_or("—").chars().take(9).collect()
}

fn metric(pair: &Value, lang: NaraDisplayLang) -> String {
    match (pair["numerator"].as_u64(), pair["denominator"].as_u64()) {
        (Some(n), Some(d)) if d > 0 && n <= d => {
            format!("{:.1}% · {n}/{d}", n as f64 / d as f64 * 100.0)
        }
        _ => lang.text("미측정", "Not measured").into(),
    }
}

fn value_cell(palette: &ThemePalette, label: &str, value: String) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(space::S1U))
        .child(div().text_color(rgb(palette.fg3)).child(label.to_owned()))
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg))
                .text_size(px(type_scale::BODY))
                .child(value),
        )
}

fn review_card(palette: &ThemePalette, basis: f32) -> Div {
    render_raised_card_column(palette)
        .max_w_full()
        .flex_1()
        .flex_basis(px(basis))
}

fn verdict_label(verdict: &Value, lang: NaraDisplayLang) -> &'static str {
    VERDICTS
        .iter()
        .find(|&&(key, _)| verdict == key)
        .map_or(lang.text("판정 전", "Not judged"), |&(_, label)| {
            lang.text(label[0], label[1])
        })
}

fn needs_review(row: &Value) -> bool {
    row["owner_verdict"].is_null() || row["owner_verdict"] == "unclear"
}

fn candidate_indices(rows: &[Value], overview: bool) -> Vec<usize> {
    rows.iter()
        .enumerate()
        .filter(|(_, row)| !overview || needs_review(row))
        .map(|(index, _)| index)
        .collect()
}

pub(super) fn review_stats(
    palette: &ThemePalette,
    stats: &Value,
    rows: &[Value],
    lang: NaraDisplayLang,
) -> Div {
    let remaining = rows.iter().filter(|r| needs_review(r)).count();
    let counts = [
        (
            lang.text("관찰 완료", "Observed"),
            IconName::Check,
            palette.done,
            total(stats, "eligible").unwrap_or_default().to_string(),
            None,
        ),
        (
            lang.text("관찰 중", "Observing"),
            IconName::Calendar,
            palette.running,
            stats["pending"].to_string(),
            None,
        ),
        (
            lang.text("확인 필요", "Needs you"),
            IconName::Alert,
            palette.needs,
            remaining.to_string(),
            Some(rows.len()),
        ),
    ];
    render_wrap_row()
        .gap(px(space::S4U))
        .children(
            counts
                .into_iter()
                .enumerate()
                .map(|(i, (label, icon, color, count, total))| {
                    review_card(palette, dim::legacy::D180)
                        .id(("evaluation-stat", i))
                        .min_h(px(dim::legacy::D110))
                        .px(px(space::S5U))
                        .pt(px(space::legacy::PX18))
                        .gap(px(space::S3U))
                        .child(
                            render_wrap_row()
                                .child(icon_svg(icon, component_size::ICON_MD, rgb(color).into()))
                                .child(render_row_title_semibold(palette).child(label)),
                        )
                        .child(
                            render_wrap_row()
                                .gap(px(space::S1U))
                                .text_size(px(type_scale::UI))
                                .child(
                                    div()
                                        .text_size(px(type_scale::DISPLAY))
                                        .line_height(px(type_scale::LH_DISPLAY))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(palette.fg))
                                        .child(count),
                                )
                                .when(lang == NaraDisplayLang::Ko, |row| row.child("건"))
                                .when_some(total, |row, n| {
                                    row.child(lang_format!(
                                        lang,
                                        "/ 후보 {n}건",
                                        "/ {n} candidates"
                                    ))
                                }),
                        )
                }),
        )
}

fn scores_row(palette: &ThemePalette, score: &Value, lang: NaraDisplayLang) -> Div {
    render_wrap_row_between().children(
        [
            (
                lang.text("결함 위치 일치", "Defect location match"),
                "spot_recall",
            ),
            (
                lang.text("정상 사례 오탐", "False alarms on clean cases"),
                "clean_false_alarm_n3",
            ),
            (
                lang.text("형식 준수", "Format followed"),
                "format_compliance",
            ),
        ]
        .into_iter()
        .map(|(label, key)| value_cell(palette, label, metric(&score[key], lang))),
    )
}

fn models(palette: &ThemePalette, data: &Value, full: bool, lang: NaraDisplayLang) -> Div {
    let scores = &data["model_scores"];
    let mut card = render_raised_card_column(palette).child(
        render_row_title_semibold(palette).child(lang.text("모델별 비교", "Comparison by model")),
    );
    if let Some(models) = scores["models"].as_object().filter(|m| !m.is_empty()) {
        card = card.child(lang_format!(
            lang,
            "평가 묶음 · {}",
            "Evaluation set · {}",
            short(&scores["seal"])
        ));
        for model in models.values() {
            let provider = model["provider"].as_str().unwrap_or("—");
            let name = model["model"].as_str().unwrap_or("—");
            card = card
                .child(
                    render_row_title_semibold(palette)
                        .max_w_full()
                        .truncate()
                        .child(format!("{provider} / {name}")),
                )
                .child(scores_row(palette, &model["score"], lang));
        }
        card =
            card.child(lang.text("정상 사례 오탐은 낮을수록 좋습니다. 분모가 0이면 미측정으로 표시합니다.", "Fewer false alarms on clean cases is better. A denominator of 0 shows as not measured."));
    } else {
        card = card.child(lang.text(
            "비교할 모델 평가 결과가 없습니다.",
            "No model evaluation results to compare.",
        ));
    }
    if full {
        card = card.child(render_row_title_semibold(palette).child(lang.text(
            "별도 재생 결과 · 공통 비교에서 제외",
            "Separate replay results · left out of the comparison",
        )));
        card = if data["review_score"].is_object() {
            card.child(scores_row(palette, &data["review_score"], lang))
        } else {
            card.child(lang.text("재생 기록 없음", "No replay records"))
        };
    }
    card
}

impl DeskApp {
    pub(super) fn sync_review_outcomes(&mut self, cx: &mut Context<Self>) {
        let available = self
            .settings_pane
            .read(cx)
            .projects
            .iter()
            .filter(|p| p.archived_at.is_none())
            .map(|p| p.id.as_str());
        if self.review_outcomes.sync_workspace(
            self.backend.connection_generation(),
            self.active_project_id.as_deref(),
            available,
        ) {
            self.load_selected_review_outcomes();
        }
    }

    fn request_review_outcomes(&mut self, project: Option<String>) {
        self.review_outcomes
            .select(self.backend.connection_generation(), project);
        self.load_selected_review_outcomes();
    }

    fn load_selected_review_outcomes(&self) {
        let state = &self.review_outcomes;
        if let Some(id) = &state.project {
            self.backend
                .load_review_outcomes(state.connection, id.clone(), state.sequence);
        }
    }

    fn pick_review_project(&mut self, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        let entries =
            project_directory(&self.settings_pane.read(cx).projects, ProjectPicker::Switch);
        self.open_directory(
            lang.text("평가 프로젝트 선택", "Choose evaluation project"),
            entries,
            |this, id, _, cx| {
                if this
                    .settings_pane
                    .read(cx)
                    .projects
                    .iter()
                    .any(|p| p.archived_at.is_none() && p.id == id)
                {
                    this.request_review_outcomes(Some(id.to_owned()));
                    this.settings_scroll.set_offset(Point::default());
                    cx.notify();
                }
            },
            cx,
        );
    }

    pub(super) fn render_review_outcomes(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let lang = self.display_lang;
        let state = &self.review_outcomes;
        let mut body = render_section_stack()
            .flex_shrink_0()
            .text_color(rgb(palette.fg2))
            .text_size(px(type_scale::UI))
            .gap(px(space::S4U));
        let Some(id) = &state.project else {
            return body.child(render_muted_note_panel(palette).child(lang.text(
                "프로젝트를 추가하면 코드 리뷰 결과를 확인할 수 있습니다.",
                "Add a project to see code review results.",
            )));
        };
        let projects = &self.settings_pane.read(cx).projects;
        let Some(project) = projects
            .iter()
            .find(|p| p.id == *id && p.archived_at.is_none())
        else {
            return body;
        };
        let title = crate::ui_components::home_project_request::home_project_label(
            id,
            &project.name,
            projects
                .iter()
                .filter(|p| p.archived_at.is_none())
                .map(|p| (p.id.as_str(), p.name.as_str())),
        );
        body = body
            .child(
                render_wrap_row_between().child(
                    render_secondary_button("evaluation-project", format!("{title}  ▾"), palette)
                        .max_w_full()
                        .min_h(px(space::legacy::PX40))
                        .text_size(px(type_scale::BODY))
                        .truncate()
                        .on_click(cx.listener(|this, _, _, cx| this.pick_review_project(cx))),
                ),
            )
            .child(render_wrap_row().children(TABS.into_iter().enumerate().map(
                |(i, (page, label))| {
                    let active = state.page == page
                        || (matches!(state.page, Page::Detail(_)) && page == Page::Candidates);
                    chip_button(
                        format!("evaluation-tab-{i}"),
                        lang.text(label[0], label[1]),
                        active,
                        false,
                        palette,
                    )
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.show_evaluation_page(page, cx)),
                    )
                },
            )));
        let mut summary = render_wrap_row().gap(px(space::S1_5U));
        if let Report::Ready(value) = &state.report
            && let Some(time) = value["at"]
                .as_i64()
                .and_then(|at| DateTime::from_timestamp(at, 0))
        {
            let stamp = time.with_timezone(&Local).format("%Y-%m-%d %H:%M");
            summary = summary
                .child(icon_svg(
                    IconName::Calendar,
                    component_size::ICON_MD,
                    rgb(palette.fg3).into(),
                ))
                .child(lang_format!(
                    lang,
                    "마지막 집계 {stamp}",
                    "Last tallied {stamp}"
                ))
                .child(lang.text("· 기준 커밋", "· Base commit"))
                .child(
                    div()
                        .px(px(space::S1_5U))
                        .py(px(space::S0_5U))
                        .rounded(px(crate::theme::radius::SM))
                        .bg(rgb(palette.s2))
                        .child(short(&value["head"])),
                )
                .when(
                    Utc::now().signed_duration_since(time).num_hours() >= 36,
                    |row| {
                        row.child(status_pill(
                            palette,
                            "●",
                            lang.text("36시간 경과", "Over 36 hours old"),
                            StatusTone::Needs,
                        ))
                    },
                );
        }
        if !matches!(state.report, Report::Loading) {
            body = body.child(
                summary.child(
                    render_secondary_button_frame("evaluation-refresh", palette)
                        .size(px(space::legacy::PX26))
                        .min_h(px(space::legacy::PX26))
                        .p(px(space::S1U))
                        .child(icon_svg(
                            IconName::Refresh,
                            component_size::ICON_MD,
                            rgb(palette.fg2).into(),
                        ))
                        .tooltip(build_room_hint_tooltip(
                            lang.text("새로고침", "Refresh"),
                            palette,
                        ))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.request_review_outcomes(this.review_outcomes.project.clone());
                            cx.notify();
                        })),
                ),
            );
        }

        if state.page == Page::Daily {
            return body
                .child(
                    render_raised_card_column(palette)
                        .child(render_row_title_semibold(palette).child(lang.text("일일 자동 수집", "Daily automatic collection")))
                        .child(
                            lang.text("프로젝트 안에서 커밋과 후속 수정 내역만 집계합니다. 코드 전송과 모델 호출은 포함하지 않습니다.", "Only counts commits and later fixes inside the project. It never sends code or calls a model."),
                        ),
                )
                .child(
                    render_raised_card_column(palette)
                        .child(render_row_title_semibold(palette).child(lang.text("모델 응답 평가", "Model response evaluation")))
                        .child(
                            lang.text("모델 호출은 별도 절차입니다. 이 화면에서는 모델을 실행하지 않습니다.", "Calling a model is a separate step. This screen never runs a model."),
                        ),
                );
        }
        let data = match &state.report {
            Report::Ready(value) => value,
            other => {
                let (heading, message) = match other {
                    Report::Loading => (None, lang.text("평가 결과를 불러오고 있습니다.", "Loading evaluation results.")),
                    Report::Missing => (
                        Some(lang.text("연결된 평가 결과 없음", "No linked evaluation results")),
                        lang.text("이 프로젝트에 저장된 평가 결과가 없습니다.", "This project has no saved evaluation results."),
                    ),
                    Report::Forbidden => (
                        Some(lang.text("읽기 권한 없음", "No read permission")),
                        lang.text("이 프로젝트의 평가 결과를 읽을 권한이 없습니다.", "You don't have permission to read this project's evaluation results."),
                    ),
                    Report::Unavailable => (
                        Some(lang.text("최신 집계 없음", "No recent tally")),
                        lang.text("최신 집계가 없습니다. 집계가 끝난 뒤 새로고침하세요.", "There is no recent tally. Refresh after the tally finishes."),
                    ),
                    _ => (
                        Some(lang.text("조회 실패", "Lookup failed")),
                        lang.text("평가 결과를 읽지 못했습니다. 연결 상태를 확인한 뒤 새로고침하세요.", "Couldn't read the evaluation results. Check the connection, then refresh."),
                    ),
                };
                return body.child(
                    render_muted_note_panel(palette)
                        .when_some(heading, |panel, heading| {
                            panel.child(render_row_title_semibold(palette).child(heading))
                        })
                        .child(message),
                );
            }
        };
        let rows = data["candidates"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        match state.page {
            Page::Overview => body
                .child(review_stats(palette, &data["stats"], rows, lang))
                .child(self.candidates(palette, data, rows, true, cx))
                .child(models(palette, data, false, lang)),
            Page::Editor => body.child(
                render_raised_card_column(palette)
                    .child(
                        render_row_title_semibold(palette)
                            .child(lang.text("평가 세트", "Evaluation set")),
                    )
                    .child(lang_format!(
                        lang,
                        "사례가 필요한 결함 {}건 · 연결 확인 {}건",
                        "{} defects need a case · {} links checked",
                        data["needs_case"],
                        data["links_checked"]
                    ))
                    .child(lang.text(
                        "저장된 집계 결과만 표시합니다.",
                        "Only shows saved tally results.",
                    )),
            ),
            Page::Models => body.child(models(palette, data, true, lang)),
            Page::Detail(index) if index < rows.len() => {
                body.child(self.candidate_detail(palette, &rows[index], cx))
            }
            _ => body.child(self.candidates(palette, data, rows, false, cx)),
        }
    }

    fn show_evaluation_page(&mut self, page: Page, cx: &mut Context<Self>) {
        self.review_outcomes.page = page;
        self.settings_scroll.set_offset(Point::default());
        cx.notify();
    }

    fn candidates(
        &self,
        palette: &'static ThemePalette,
        data: &Value,
        rows: &[Value],
        short_list: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let lang = self.display_lang;
        let indices = candidate_indices(rows, short_list);
        let heading = if short_list {
            lang.text("확인이 필요한 결함 후보", "Defect candidates to check")
        } else {
            lang.text("후속 수정 후보", "Later-fix candidates")
        };
        let header =
            render_wrap_row_between()
                .child(
                    render_row_title_semibold(palette)
                        .text_size(px(type_scale::TITLE))
                        .child(lang_format!(
                            lang,
                            "{heading} · {}건",
                            "{heading} · {}",
                            indices.len()
                        )),
                )
                .when(short_list, |row| {
                    row.child(
                        render_secondary_button(
                            "evaluation-show-all",
                            lang.text("전체 보기", "View all"),
                            palette,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.show_evaluation_page(Page::Candidates, cx)
                        })),
                    )
                })
                .when(!short_list, |row| {
                    row.child(lang.text("최대 10건", "Up to 10"))
                });
        let section = render_section_stack().child(header);
        let mut card = render_raised_card_column(palette)
            .p(gpui::Pixels::ZERO)
            .gap(gpui::Pixels::ZERO)
            .overflow_hidden();
        if indices.is_empty() {
            card = card.child(div().p(px(space::S4U)).child(lang.text(
                "표시할 후속 수정 후보가 없습니다.",
                "No later-fix candidates to show.",
            )));
        }
        for i in indices.into_iter().take(if short_list { 3 } else { 10 }) {
            let row = &rows[i];
            let route = if row["via_inner_merge"] == true {
                lang.text("병합 내부", "Inside a merge")
            } else {
                lang.text("직접 연결", "Direct link")
            };
            let label = verdict_label(&row["owner_verdict"], lang);
            card = card.child(
                render_wrap_row_between()
                    .id(("evaluation-candidate", i))
                    .cursor_pointer()
                    .px(px(space::S5U))
                    .py(px(space::S4U))
                    .min_h(px(space::legacy::PX36 + space::legacy::PX40))
                    .hover(|s| s.bg(rgb(palette.s2)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.show_evaluation_page(Page::Detail(i), cx)
                    }))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(space::S1U))
                            .line_height(px(type_scale::LH_UI))
                            .child(
                                render_row_title_semibold(palette)
                                    .line_height(px(type_scale::LH_BODY))
                                    .child(lang_format!(
                                        lang,
                                        "{}일 후 수정",
                                        "Fixed after {} days",
                                        row["days"]
                                    )),
                            )
                            .child(label),
                    )
                    .child(status_pill(palette, "●", route, StatusTone::Idle))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(space::S2U))
                            .child(format!(
                                "{} → {}",
                                short(&row["origin"]),
                                short(&row["fix"])
                            ))
                            .child(icon_svg(
                                IconName::ChevronRight,
                                component_size::ICON_MD,
                                rgb(palette.fg3).into(),
                            )),
                    ),
            );
        }
        let stats = &data["stats"];
        section.child(card.child(render_muted_note_panel(palette).child(lang_format!(lang, "관찰 완료 기준 · 직접 연결 {}건 · 병합 내부 포함 {}건. 같은 수정이 두 항목에 포함될 수 있어 합산하지 않습니다.", "Observed only · {} direct links · {} including those inside merges. One fix can be in both, so they aren't added up.",total(stats,"direct").unwrap_or_default(),total(stats,"upper").unwrap_or_default()))))
    }

    fn candidate_detail(
        &self,
        palette: &'static ThemePalette,
        row: &Value,
        cx: &mut Context<Self>,
    ) -> Div {
        let lang = self.display_lang;
        let commits = render_wrap_row().gap(px(space::S4U)).children(
            [
                ("origin", lang.text("원인 커밋", "Origin commit")),
                ("fix", lang.text("수정 커밋", "Fix commit")),
            ]
            .into_iter()
            .enumerate()
            .map(|(i, (key, label))| {
                review_card(palette, dim::legacy::D240)
                    .id(("evaluation-commit", i))
                    .p(px(space::legacy::PX22))
                    .child(
                        render_wrap_row()
                            .child(render_row_title_semibold(palette).child(label))
                            .child(short(&row[key])),
                    )
                    .child(
                        render_muted_note_panel(palette)
                            .child(row[key].as_str().unwrap_or("—").to_owned()),
                    )
            }),
        );
        let verdict = render_raised_card_column(palette)
            .p(px(space::legacy::PX22))
            .gap(px(space::S4U))
            .child(
                render_row_title_semibold(palette).child(lang.text("사용자 판정", "Your judgment")),
            )
            .child(verdict_label(&row["owner_verdict"], lang));
        render_section_stack()
            .child(
                render_wrap_row().child(
                    render_secondary_button(
                        "evaluation-back",
                        lang.text("← 후보 목록", "← Candidates"),
                        palette,
                    )
                    .on_click(
                        cx.listener(|this, _, _, cx| {
                            this.show_evaluation_page(Page::Candidates, cx)
                        }),
                    ),
                ),
            )
            .child(
                render_row_title_semibold(palette)
                    .text_size(px(type_scale::H2))
                    .child(lang.text("결함 후보 상세", "Defect candidate details")),
            )
            .child(lang.text(
                "후속 수정만으로 결함을 확정할 수 없습니다.",
                "A later fix alone doesn't confirm a defect.",
            ))
            .child(commits)
            .child(verdict)
    }
}

#[cfg(feature = "test-support")]
impl DeskApp {
    pub(super) fn review_outcomes_missing_project(&self) -> Option<&str> {
        match self.review_outcomes.report {
            Report::Missing => self.review_outcomes.project.as_deref(),
            _ => None,
        }
    }

    pub(super) fn review_outcomes_daily_open(&self) -> bool {
        self.review_outcomes.page == Page::Daily
    }

    #[cfg(not(feature = "gallery-observe"))]
    pub(super) fn open_review_outcomes_daily(&mut self, cx: &mut Context<Self>) {
        self.show_evaluation_page(Page::Daily, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn review_outcomes_preserve_detail_targets_when_overview_skips_decided_rows() {
        let rows = [
            json!({"owner_verdict":"true_defect"}),
            json!({"owner_verdict":null}),
            json!({"owner_verdict":"false_positive"}),
            json!({"owner_verdict":"unclear"}),
            json!({"owner_verdict":"non_reviewable_escape"}),
        ];
        assert_eq!(candidate_indices(&rows, true), vec![1, 3]);
        assert_eq!(candidate_indices(&rows, false), vec![0, 1, 2, 3, 4]);
        assert!(candidate_indices(&rows[..1], true).is_empty());
    }

    #[test]
    fn review_outcomes_label_every_stored_verdict_and_unjudged_rows() {
        for (stored, label) in [
            (json!("true_defect"), "실제 결함"),
            (json!("false_positive"), "오탐"),
            (json!("non_reviewable_escape"), "리뷰로 찾기 어려움"),
            (json!("unclear"), "판단 보류"),
            (Value::Null, "판정 전"),
        ] {
            assert_eq!(
                verdict_label(&stored, crate::ui_components::nara::NaraDisplayLang::Ko),
                label,
                "{stored}"
            );
            assert_eq!(
                verdict_label(
                    &json!({"owner_verdict": stored})["owner_verdict"],
                    crate::ui_components::nara::NaraDisplayLang::Ko
                ),
                label
            );
        }
        assert_eq!(
            verdict_label(
                &json!({})["owner_verdict"],
                crate::ui_components::nara::NaraDisplayLang::Ko
            ),
            "판정 전"
        );
    }

    #[test]
    fn review_outcomes_reject_unsealed_and_inconsistent_results_before_display() {
        let measured = json!({"numerator":2,"denominator":3,"ratio":2.0/3.0});
        let empty = json!({"numerator":0,"denominator":0,"ratio":null});
        let score = json!({
            "recall":measured,"spot_recall":measured,"clean_false_alarm_n3":empty,
            "format_compliance":measured,"total_cases":3,"excluded_from_recall_cases":0
        });
        let bucket = json!({"eligible":4,"direct":2,"upper":3});
        let valid = json!({
            "at":100,"head":"a".repeat(40),
            "stats":{"small":bucket,"large":bucket,"pending":9},
            "feedback":{"true_defect":0,"false_positive":0,"non_reviewable_escape":0,"unclear":0},
            "needs_case":1,"links_checked":4,
            "candidates":[{"origin":"b".repeat(40),"fix":"c".repeat(40),"days":1.25,"via_inner_merge":true,"owner_verdict":null}],
            "review_score":score,
            "model_scores":{"project":"project-a","seal":"4".repeat(64),"models":{
                "entry":{"provider":"local","model":"example","run":"B".repeat(64),"at":100,"score":score}
            }}
        });
        let mut state = ReviewOutcomes::default();
        state.select(1, Some("A".into()));
        assert!(state.accept(1, "A", state.sequence, Ok(valid.clone())));
        assert!(matches!(state.report, Report::Ready(_)));
        for (path, bad) in [
            ("/model_scores/seal", json!("")),
            ("/model_scores/seal", json!("z".repeat(64))),
            ("/model_scores/models/entry/run", json!("abc")),
            ("/model_scores/models/entry/model", json!(" ")),
            ("/model_scores/models/entry/at", json!(8_640_000_000_001u64)),
            (
                "/model_scores/models/entry/score/spot_recall/ratio",
                json!(0.9),
            ),
            ("/review_score/clean_false_alarm_n3/ratio", json!(0)),
            ("/review_score/format_compliance/numerator", json!(4)),
            ("/review_score/recall/ratio", Value::Null),
            ("/review_score/total_cases", json!(-1)),
            ("/head", json!("bad")),
            ("/stats/large/direct", json!(9_007_199_254_740_992u64)),
            ("/feedback/unclear", Value::Null),
            ("/candidates/0/days", json!(-1.0)),
            ("/candidates/0/owner_verdict", json!("unknown")),
        ] {
            let mut report = valid.clone();
            *report.pointer_mut(path).unwrap() = bad;
            state.select(1, Some("A".into()));
            assert!(state.accept(1, "A", state.sequence, Ok(report)));
            assert!(matches!(state.report, Report::Failed), "{path}");
        }
        let mut unmeasured = valid;
        unmeasured["model_scores"] = Value::Null;
        unmeasured["review_score"] = Value::Null;
        assert!(valid_report(&unmeasured));
        unmeasured.as_object_mut().unwrap().remove("review_score");
        assert!(!valid_report(&unmeasured));
    }

    #[test]
    fn review_outcomes_keep_manual_selection_until_workspace_switches() {
        let mut state = ReviewOutcomes::default();
        let available = ["A", "B", "C"];
        assert!(state.sync_workspace(1, Some("A"), available.into_iter()));
        assert_eq!(state.project.as_deref(), Some("A"));
        state.select(1, Some("B".into()));
        let manual = state.sequence;
        assert!(!state.sync_workspace(1, Some("A"), available.into_iter()));
        assert_eq!(state.project.as_deref(), Some("B"));
        assert_eq!(state.sequence, manual);
        assert!(state.sync_workspace(1, Some("C"), available.into_iter()));
        assert_eq!(state.project.as_deref(), Some("C"));
        assert!(!state.accept(1, "B", manual, Err(Some(404))));
        assert!(!state.sync_workspace(1, Some("C"), available.into_iter()));
        state.select(1, Some("B".into()));
        assert!(state.sync_workspace(1, Some("C"), ["A", "C"].into_iter()));
        assert_eq!(state.project.as_deref(), Some("C"));
        assert!(state.sync_workspace(2, Some("C"), available.into_iter()));
        assert!(state.sync_workspace(2, None, std::iter::empty()));
        assert!(matches!(state.report, Report::Empty));
    }

    #[test]
    fn review_outcomes_reject_stale_replies_after_switch_and_reconnect() {
        let mut state = ReviewOutcomes::default();
        state.select(1, Some("A".into()));
        let old = state.sequence;
        state.select(1, Some("B".into()));
        state.select(1, Some("A".into()));
        let seq = state.sequence;
        assert!(!state.accept(1, "A", old, Err(Some(404))));
        assert!(!state.accept(1, "B", seq, Err(Some(404))));
        assert!(!state.accept(2, "A", seq, Err(Some(404))));
        assert!(state.accept(1, "A", seq, Err(Some(404))));
        assert!(matches!(state.report, Report::Missing));
        state.select(2, Some("A".into()));
        assert!(matches!(state.report, Report::Loading));
        assert!(state.accept(2, "A", state.sequence, Err(None)));
        assert!(matches!(state.report, Report::Failed));
    }

    #[test]
    fn review_outcomes_never_coerce_missing_measurements_to_zero() {
        assert_eq!(
            metric(
                &json!({"numerator":0,"denominator":0}),
                crate::ui_components::nara::NaraDisplayLang::Ko
            ),
            "미측정"
        );
        assert_eq!(
            metric(
                &json!({"numerator":2,"denominator":1}),
                crate::ui_components::nara::NaraDisplayLang::Ko
            ),
            "미측정"
        );
        assert_eq!(
            metric(
                &json!({"numerator":0,"denominator":3}),
                crate::ui_components::nara::NaraDisplayLang::Ko
            ),
            "0.0% · 0/3"
        );
        assert_eq!(
            metric(
                &json!({"numerator":1,"denominator":3}),
                crate::ui_components::nara::NaraDisplayLang::Ko
            ),
            "33.3% · 1/3"
        );
        assert!(!valid_report(&json!({"candidates":[]})));
    }
}
