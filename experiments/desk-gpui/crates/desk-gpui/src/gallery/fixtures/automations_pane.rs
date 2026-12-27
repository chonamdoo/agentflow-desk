use std::sync::Arc;

use desk_protocol::{AutomationRecord, AutomationRunRecord, ProjectAutomationSettings};
use gpui::{AppContext, IntoElement, ParentElement, Styled, div};
use serde_json::json;

use super::{gallery_entries, rt, sv};
use crate::automations_pane::{AutomationsPane, AutomationsPaneCallbacks, AutomationsTab};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::ui_components::nara::NaraDisplayLang;

const SOURCES: &[&str] = &["automations_pane.rs"];
const LONG_NAME: &str = "매우긴자동화규칙이름-배포전회귀검증및보안감사정기실행파이프라인-20261208";
const LONG_DESC: &str =
    "https://ci.internal.example.com/automations/nightly-regression/long-pipeline-description";

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(AutomationsPane, SOURCES;
    "typical", Typical, typical, || sv(&["자동화 관리", "아침 PR 요약"]), None;
    "empty", Empty, empty, || sv(&["자동화 관리", "등록된 자동화가 없습니다."]), None;
    "dense", Dense, dense, || sv(&["자동화 관리", "아침 PR 요약", "야간 회귀 점검"]), None;
    "english", Dense, english, || sv(&["Manage automations", "아침 PR 요약", "!text:자동화 관리"]), None;
    "long-text", LongText, long_text, || sv(&["자동화 관리", LONG_NAME]), None;
    "edit-kept-values", LongText, edit_kept_values, || sv(&["자동화 수정", "아래 값은 이 화면에서 고칠 수 없습니다. 저장해도 그대로 남습니다."]), None;
);

fn sample_automation(
    id: &str,
    name: &str,
    desc: &str,
    enabled: bool,
    cron: Option<&str>,
) -> AutomationRecord {
    let trigger = match cron {
        Some(expr) => json!({ "type": "cron", "cron": expr }),
        None => json!({ "type": "manual" }),
    };
    AutomationRecord {
        id: id.to_string(),
        name: name.to_string(),
        description: Some(desc.to_string()),
        enabled,
        source: "project".to_string(),
        trigger,
        action: json!({ "type": "session" }),
        created_at: "2026-12-08T00:00:00Z".to_string(),
        updated_at: "2026-12-08T00:00:00Z".to_string(),
        ..Default::default()
    }
}

fn sample_run(id: &str, auto_id: &str, status: &str, purpose: &str) -> AutomationRunRecord {
    AutomationRunRecord {
        id: id.to_string(),
        automation_id: auto_id.to_string(),
        project_id: Some("proj-1".to_string()),
        status: status.to_string(),
        triggered_by: "schedule".to_string(),
        purpose: purpose.to_string(),
        work_key: format!("wk-{id}"),
        started_at: "2026-12-08T09:00:00Z".to_string(),
        ..Default::default()
    }
}

fn build_pane(
    fx: &mut FixtureCx,
    tab: AutomationsTab,
    autos: Vec<AutomationRecord>,
    runs: Vec<AutomationRunRecord>,
    settings: Option<ProjectAutomationSettings>,
) -> GalleryView {
    build_pane_in(fx, NaraDisplayLang::Ko, tab, autos, runs, settings)
}

fn build_pane_in(
    fx: &mut FixtureCx,
    lang: NaraDisplayLang,
    tab: AutomationsTab,
    autos: Vec<AutomationRecord>,
    runs: Vec<AutomationRunRecord>,
    settings: Option<ProjectAutomationSettings>,
) -> GalleryView {
    let theme = fx.theme;
    let runtime = rt();
    let entity = fx.app.new(|cx| {
        let mut pane = AutomationsPane::new(
            cx,
            runtime,
            AutomationsPaneCallbacks {
                on_open_schedule: Arc::new(|| {}),
                on_open_session: Arc::new(|_| {}),
            },
        );
        pane.display_lang = lang;
        pane.set_theme(theme, cx);
        pane.sync_project_context(
            Some("proj-1".to_string()),
            Some("AgentFlow Desk".to_string()),
            cx,
        );
        pane.active_tab = tab;
        pane.seed_fixtures(autos, runs, settings);
        pane
    });
    Box::new(move || div().size_full().child(entity.clone()).into_any_element())
}

fn typical(fx: &mut FixtureCx) -> GalleryView {
    build_pane(
        fx,
        AutomationsTab::List,
        vec![sample_automation(
            "auto-1",
            "아침 PR 요약",
            "열린 PR 변경 사항을 매일 오전 요약합니다.",
            true,
            Some("0 9 * * 1-5"),
        )],
        vec![sample_run("run-1", "auto-1", "succeeded", "아침 PR 요약")],
        None,
    )
}

fn empty(fx: &mut FixtureCx) -> GalleryView {
    build_pane(fx, AutomationsTab::List, Vec::new(), Vec::new(), None)
}

fn dense(fx: &mut FixtureCx) -> GalleryView {
    dense_in(fx, NaraDisplayLang::Ko)
}

fn english(fx: &mut FixtureCx) -> GalleryView {
    dense_in(fx, NaraDisplayLang::En)
}

fn dense_in(fx: &mut FixtureCx, lang: NaraDisplayLang) -> GalleryView {
    build_pane_in(
        fx,
        lang,
        AutomationsTab::List,
        vec![
            sample_automation(
                "auto-1",
                "아침 PR 요약",
                "열린 PR 요약",
                true,
                Some("0 9 * * 1-5"),
            ),
            sample_automation(
                "auto-2",
                "야간 회귀 점검",
                "전체 테스트 스위트 실행",
                true,
                Some("0 2 * * *"),
            ),
            sample_automation(
                "auto-3",
                "릴리즈 노트 초안",
                "수동 변경 로그 정리",
                false,
                None,
            ),
        ],
        vec![
            sample_run("run-1", "auto-1", "succeeded", "아침 PR 요약"),
            sample_run("run-2", "auto-2", "running", "야간 회귀 점검"),
            sample_run("run-3", "auto-3", "failed", "릴리즈 노트 초안"),
        ],
        Some(ProjectAutomationSettings {
            project_id: "proj-1".to_string(),
            enabled: true,
            ..Default::default()
        }),
    )
}

fn long_text(fx: &mut FixtureCx) -> GalleryView {
    build_pane(
        fx,
        AutomationsTab::List,
        vec![sample_automation(
            "auto-long",
            LONG_NAME,
            LONG_DESC,
            true,
            Some("0 9 * * 1-5"),
        )],
        Vec::new(),
        None,
    )
}

fn edit_kept_values(fx: &mut FixtureCx) -> GalleryView {
    let auto = AutomationRecord {
        id: "e7814308-f4bd-4ff1-b7c8-33f973f1da15".to_string(),
        name: "병합된 PR 정리".to_string(),
        description: Some("main에 병합된 PR을 분류합니다.".to_string()),
        enabled: true,
        source: "user".to_string(),
        trigger: json!({
            "event": "pr.merged",
            "filter": { "branches": ["main"] },
            "type": "event"
        }),
        action: json!({
            "autonomy": "read_only",
            "effort": "high",
            "instructions": "병합된 PR의 후속 이슈를 찾아 분류해 주세요.",
            "model": "opus",
            "type": "triage"
        }),
        target: json!({ "projectId": "proj-1", "type": "project" }),
        guards: json!({
            "catchUpMissed": false,
            "maxConcurrent": 1,
            "maxPerDay": 5,
            "overlapPolicy": "skip-if-running"
        }),
        created_at: "2026-12-22T15:30:01.028016+00:00".to_string(),
        updated_at: "2026-12-22T15:30:01.028016+00:00".to_string(),
        ..Default::default()
    };
    let theme = fx.theme;
    let runtime = rt();
    let entity = fx.app.new(|cx| {
        let mut pane = AutomationsPane::new(
            cx,
            runtime,
            AutomationsPaneCallbacks {
                on_open_schedule: Arc::new(|| {}),
                on_open_session: Arc::new(|_| {}),
            },
        );
        pane.set_theme(theme, cx);
        pane.open_edit_editor(&auto, cx);
        pane.seed_fixtures(vec![auto], Vec::new(), None);
        pane
    });
    Box::new(move || div().size_full().child(entity.clone()).into_any_element())
}
