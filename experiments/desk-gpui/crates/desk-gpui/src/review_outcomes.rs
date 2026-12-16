use crate::settings_code_review::chip_button;
use crate::theme::{StatusTone, ThemePalette, space, status_pill, type_scale};
use crate::ui_components::{
    render_muted_note_panel, render_raised_card_column, render_row_title_semibold,
    render_secondary_button, render_section_stack, render_wrap_row, render_wrap_row_between,
};
use crate::{DeskApp, ProjectPicker, project_directory};
use chrono::{DateTime, Local, Utc};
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

const TABS: [(Page, &str); 5] = [
    (Page::Overview, "평가"),
    (Page::Candidates, "결함 후보"),
    (Page::Editor, "평가 세트"),
    (Page::Models, "모델 비교"),
    (Page::Daily, "일일 집계"),
];

const VERDICTS: [(&str, &str); 4] = [
    ("true_defect", "실제 결함"),
    ("false_positive", "오탐"),
    ("non_reviewable_escape", "리뷰로 찾기 어려움"),
    ("unclear", "판단 보류"),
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

fn valid_report(data: &Value) -> bool {
    data["at"]
        .as_i64()
        .and_then(|at| DateTime::from_timestamp(at, 0))
        .is_some()
        && data["head"].is_string()
        && data["stats"]["pending"].is_u64()
        && ["eligible", "direct", "upper"]
            .iter()
            .all(|field| total(&data["stats"], field).is_some())
        && data["needs_case"].is_u64()
        && data["links_checked"].is_u64()
        && data["candidates"].as_array().is_some_and(|items| {
            items.len() <= 10
                && items.iter().all(|row| {
                    row["origin"].is_string()
                        && row["fix"].is_string()
                        && row["days"].is_number()
                        && row["via_inner_merge"].is_boolean()
                })
        })
}

fn total(stats: &Value, key: &str) -> Option<u64> {
    stats["small"][key]
        .as_u64()?
        .checked_add(stats["large"][key].as_u64()?)
}

fn short(value: &Value) -> String {
    value.as_str().unwrap_or("—").chars().take(9).collect()
}

fn metric(pair: &Value) -> String {
    match (pair["numerator"].as_u64(), pair["denominator"].as_u64()) {
        (Some(n), Some(d)) if d > 0 && n <= d => {
            format!("{:.1}% · {n}/{d}", n as f64 / d as f64 * 100.0)
        }
        _ => "미측정".into(),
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

fn scores_row(palette: &ThemePalette, score: &Value) -> Div {
    render_wrap_row_between().children(
        [
            ("결함 위치 일치", "spot_recall"),
            ("정상 사례 오탐", "clean_false_alarm_n3"),
            ("형식 준수", "format_compliance"),
        ]
        .into_iter()
        .map(|(label, key)| value_cell(palette, label, metric(&score[key]))),
    )
}

fn models(palette: &ThemePalette, data: &Value, full: bool) -> Div {
    let scores = &data["model_scores"];
    let mut card = render_raised_card_column(palette)
        .child(render_row_title_semibold(palette).child("모델별 비교"));
    if let Some(models) = scores["models"]
        .as_object()
        .filter(|m| !m.is_empty() && scores["seal"].is_string())
    {
        card = card.child(format!("평가 묶음 · {}", short(&scores["seal"])));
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
                .child(scores_row(palette, &model["score"]));
        }
        card =
            card.child("정상 사례 오탐은 낮을수록 좋습니다. 분모가 0이면 미측정으로 표시합니다.");
    } else {
        card = card.child("비교할 모델 평가 결과가 없습니다.");
    }
    if full {
        card = card
            .child(render_row_title_semibold(palette).child("별도 재생 결과 · 공통 비교에서 제외"));
        card = if data["review_score"].is_object() {
            card.child(scores_row(palette, &data["review_score"]))
        } else {
            card.child("재생 기록 없음")
        };
    }
    card
}

fn pending(palette: &'static ThemePalette, id: &'static str, label: &'static str) -> Div {
    render_wrap_row()
        .child(chip_button(id, label, false, true, palette))
        .child(status_pill(palette, "●", "연결 대기", StatusTone::Needs))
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
        let entries =
            project_directory(&self.settings_pane.read(cx).projects, ProjectPicker::Switch);
        self.open_directory(
            "평가 프로젝트 선택",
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
        let state = &self.review_outcomes;
        let mut body = render_section_stack()
            .flex_shrink_0()
            .text_color(rgb(palette.fg2))
            .text_size(px(type_scale::XS2));
        let Some(id) = &state.project else {
            return body.child(
                render_muted_note_panel(palette)
                    .child("프로젝트를 추가하면 코드 리뷰 결과를 확인할 수 있습니다."),
            );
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
                render_wrap_row_between()
                    .child(
                        render_secondary_button(
                            "evaluation-project",
                            format!("{title}  ▾"),
                            palette,
                        )
                        .max_w_full()
                        .truncate()
                        .on_click(cx.listener(|this, _, _, cx| this.pick_review_project(cx))),
                    )
                    .when(!matches!(state.report, Report::Loading), |row| {
                        row.child(
                            render_secondary_button("evaluation-refresh", "새로고침", palette)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.request_review_outcomes(
                                        this.review_outcomes.project.clone(),
                                    );
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .child(render_wrap_row().children(TABS.into_iter().enumerate().map(
                |(i, (page, label))| {
                    let active = state.page == page
                        || (matches!(state.page, Page::Detail(_)) && page == Page::Candidates);
                    chip_button(format!("evaluation-tab-{i}"), label, active, false, palette)
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.show_evaluation_page(page, cx)),
                        )
                },
            )));
        if state.page == Page::Daily {
            return body.child(render_raised_card_column(palette)
                .child(render_row_title_semibold(palette).child("일일 자동 수집"))
                .child("프로젝트 안에서 커밋과 후속 수정 내역만 집계합니다. 코드 전송과 모델 호출은 포함하지 않습니다.")
                .child(pending(palette,"evaluation-schedule","예약 설정")))
                .child(render_raised_card_column(palette)
                    .child(render_row_title_semibold(palette).child("모델 응답 평가"))
                    .child("모델 호출은 별도 절차입니다. 이 화면에서는 모델을 실행하지 않습니다.")
                    .child(pending(palette,"evaluation-grade","응답 채점")));
        }
        let data = match &state.report {
            Report::Ready(value) => value,
            other => {
                let message = match other {
                    Report::Loading => "평가 결과를 불러오고 있습니다.",
                    Report::Missing => {
                        "조회 연결 대기 · 프로젝트에 평가 데이터가 연결되지 않았습니다."
                    }
                    Report::Forbidden => "이 프로젝트의 평가 결과를 읽을 권한이 없습니다.",
                    Report::Unavailable => "최신 집계가 없습니다. 집계가 끝난 뒤 새로고침하세요.",
                    _ => "조회 실패 · 연결 상태와 프로젝트 권한을 확인한 뒤 새로고침하세요.",
                };
                return body.child(render_muted_note_panel(palette).child(message));
            }
        };
        if let Some(time) = data["at"]
            .as_i64()
            .and_then(|at| DateTime::from_timestamp(at, 0))
        {
            let stamp = time.with_timezone(&Local).format("%Y-%m-%d %H:%M");
            body = body.child(
                render_wrap_row()
                    .child(format!(
                        "최근 집계 {stamp} · 기준 커밋 {}",
                        short(&data["head"])
                    ))
                    .when(
                        Utc::now().signed_duration_since(time).num_hours() >= 36,
                        |row| {
                            row.child(status_pill(palette, "●", "36시간 경과", StatusTone::Needs))
                        },
                    ),
            );
        }
        let rows = data["candidates"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        match state.page {
            Page::Overview => {
                let remaining = rows
                    .iter()
                    .filter(|r| r["owner_verdict"].is_null() || r["owner_verdict"] == "unclear")
                    .count();
                body.child(
                    render_raised_card_column(palette).child(
                        render_wrap_row_between()
                            .child(value_cell(
                                palette,
                                "관찰 완료",
                                format!(
                                    "{}건",
                                    total(&data["stats"], "eligible").unwrap_or_default()
                                ),
                            ))
                            .child(value_cell(
                                palette,
                                "관찰 중",
                                format!("{}건", data["stats"]["pending"]),
                            ))
                            .child(value_cell(
                                palette,
                                "확인 필요",
                                format!("후보 {}건 중 {remaining}건", rows.len()),
                            )),
                    ),
                )
                .child(self.candidates(palette, data, rows, true, cx))
                .child(models(palette, data, false))
            }
            Page::Editor => body.child(
                render_raised_card_column(palette)
                    .child(render_row_title_semibold(palette).child("평가 세트"))
                    .child(format!(
                        "사례가 필요한 결함 {}건 · 연결 확인 {}건",
                        data["needs_case"], data["links_checked"]
                    ))
                    .child("편집 가능한 원본 변경 내용이 없습니다.")
                    .child(pending(palette, "evaluation-build", "평가 세트 생성")),
            ),
            Page::Models => body.child(models(palette, data, true)),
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
        let mut card = render_raised_card_column(palette).child(
            render_wrap_row_between()
                .child(
                    render_row_title_semibold(palette)
                        .child(format!("후속 수정 후보 · {}건", rows.len())),
                )
                .when(short_list && rows.len() > 3, |row| {
                    row.child(
                        render_secondary_button("evaluation-show-all", "전체 보기", palette)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_evaluation_page(Page::Candidates, cx)
                            })),
                    )
                })
                .when(!short_list, |row| row.child("최대 10건")),
        );
        if rows.is_empty() {
            return card.child("표시할 후속 수정 후보가 없습니다.");
        }
        for (i, row) in rows
            .iter()
            .take(if short_list { 3 } else { 10 })
            .enumerate()
        {
            let route = if row["via_inner_merge"] == true {
                "병합 내부"
            } else {
                "직접 연결"
            };
            let label = VERDICTS
                .iter()
                .find(|(key, _)| row["owner_verdict"] == *key)
                .map(|(_, label)| *label)
                .unwrap_or("미판정");
            card = card.child(
                render_wrap_row_between()
                    .id(("evaluation-candidate", i))
                    .cursor_pointer()
                    .py(px(space::S2U))
                    .hover(|s| s.bg(rgb(palette.s2)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.show_evaluation_page(Page::Detail(i), cx)
                    }))
                    .child(render_row_title_semibold(palette).child(format!(
                        "{} → {}",
                        short(&row["origin"]),
                        short(&row["fix"])
                    )))
                    .child(format!("{}일 후 · {route}", row["days"]))
                    .child(status_pill(palette, "●", label, StatusTone::Idle)),
            );
        }
        let stats = &data["stats"];
        card.child(render_muted_note_panel(palette).child(format!("관찰 완료 기준 · 직접 연결 {}건 · 병합 내부 포함 {}건. 같은 수정이 두 항목에 포함될 수 있어 합산하지 않습니다.",total(stats,"direct").unwrap_or_default(),total(stats,"upper").unwrap_or_default())))
    }

    fn candidate_detail(
        &self,
        palette: &'static ThemePalette,
        row: &Value,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut card=render_raised_card_column(palette)
            .child(render_wrap_row().child(render_secondary_button("evaluation-back","← 후보 목록",palette)
                .on_click(cx.listener(|this,_,_,cx|this.show_evaluation_page(Page::Candidates,cx)))))
            .child("후속 수정만으로 결함을 확정할 수 없습니다. 원인 커밋과 수정 커밋을 함께 확인하세요.");
        for (key, label) in [("origin", "원인 커밋"), ("fix", "수정 커밋")] {
            card = card
                .child(render_row_title_semibold(palette).child(label))
                .child(
                    render_muted_note_panel(palette)
                        .child(row[key].as_str().unwrap_or("—").to_owned()),
                );
        }
        card.child(
            render_row_title_semibold(palette).child(if row["owner_verdict"].is_null() {
                "사용자 판정 · 미판정"
            } else {
                "사용자 판정"
            }),
        )
        .child(
            render_wrap_row().children(VERDICTS.into_iter().map(|(key, label)| {
                chip_button(key, label, row["owner_verdict"] == key, true, palette)
            })),
        )
        .child(pending(palette, "evaluation-save", "판정 저장"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
        assert_eq!(metric(&json!({"numerator":0,"denominator":0})), "미측정");
        assert_eq!(metric(&json!({"numerator":2,"denominator":1})), "미측정");
        assert_eq!(
            metric(&json!({"numerator":0,"denominator":3})),
            "0.0% · 0/3"
        );
        assert_eq!(
            metric(&json!({"numerator":1,"denominator":3})),
            "33.3% · 1/3"
        );
        assert!(!valid_report(&json!({"candidates":[]})));
    }
}
