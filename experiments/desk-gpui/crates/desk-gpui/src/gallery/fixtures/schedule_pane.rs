use std::sync::Arc;

use desk_protocol::{
    ScheduleCalendarResponse, ScheduleOccurrenceItem, ScheduleRoutineItem, ScheduleUpcomingItem,
};
use gpui::{AppContext, IntoElement, ParentElement, Styled, div};

use super::{gallery_entries, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::schedule_pane::{CivilDate, SchedulePane, SchedulePaneCallbacks, ScheduleViewMode};
use crate::ui_components::nara::NaraDisplayLang;

const SOURCES: &[&str] = &["schedule_pane.rs"];
const LONG_TITLE: &str = "긴스케줄제목-배포전회귀검증및보안감사결과종합요약리포트작성-20261208";
const BASE_UTC_MS: i64 = 1_796_688_000_000;

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(SchedulePane, SOURCES;
    "typical", Typical, typical, || sv(&["새 스케줄", "아침 스탠드업 요약"]), None;
    "empty", Empty, empty, || sv(&["새 스케줄", "예정된 스케줄이 없습니다"]), None;
    "dense", Dense, dense, || sv(&["새 스케줄", "아침 스탠드업 요약", "야간 빌드 점검"]), None;
    "english", Dense, english, || sv(&["New schedule", "아침 스탠드업 요약", "!text:새 스케줄"]), None;
    "blocked", Blocked, blocked, || sv(&["새 스케줄", "캘린더 일정을 불러오지 못했습니다.", "id:schedule-error-retry", "불러오지 못함", "예정된 실행을 불러오지 못했습니다.", "!text:일정 없음", "!text:예정된 스케줄이 없습니다", "!id:schedule-sidebar-empty-cta"]), None;
    "long-text", LongText, long_text, || sv(&["새 스케줄", LONG_TITLE]), None;
);

fn noop_callbacks() -> SchedulePaneCallbacks {
    SchedulePaneCallbacks {
        on_reload_range: Arc::new(|_, _, _, _| {}),
        on_new_schedule: Arc::new(|| {}),
        on_edit_routine: Arc::new(|_, _| {}),
        on_run_routine: Arc::new(|_, _| {}),
        on_toggle_pause: Arc::new(|_, _, _| {}),
        on_delete_routine: Arc::new(|_, _| {}),
        on_open_bot: Arc::new(|_| {}),
        on_open_automations: Arc::new(|| {}),
    }
}

fn routine(
    id: &str,
    bot_name: &str,
    title: &str,
    status: &str,
    next_ms: i64,
) -> ScheduleRoutineItem {
    ScheduleRoutineItem {
        routine_id: id.to_string(),
        bot_id: format!("bot-{id}"),
        bot_name: bot_name.to_string(),
        title: title.to_string(),
        schedule_mode: "daily".to_string(),
        cron: Some("0 9 * * *".to_string()),
        schedule_summary: "매일 09:00".to_string(),
        timezone: "Asia/Seoul".to_string(),
        paused: status == "paused",
        state: status.to_string(),
        next_run_at_ms: Some(next_ms),
        ..Default::default()
    }
}

fn occ(
    id: &str,
    routine_id: &str,
    bot_name: &str,
    title: &str,
    at_ms: i64,
    status: &str,
) -> ScheduleOccurrenceItem {
    ScheduleOccurrenceItem {
        id: id.to_string(),
        routine_id: routine_id.to_string(),
        bot_id: format!("bot-{routine_id}"),
        bot_name: bot_name.to_string(),
        title: title.to_string(),
        scheduled_at_ms: at_ms,
        status: status.to_string(),
        schedule_summary: "매일 09:00".to_string(),
        ..Default::default()
    }
}

fn upcoming(routine_id: &str, bot_name: &str, title: &str, at_ms: i64) -> ScheduleUpcomingItem {
    ScheduleUpcomingItem {
        routine_id: routine_id.to_string(),
        bot_id: format!("bot-{routine_id}"),
        bot_name: bot_name.to_string(),
        title: title.to_string(),
        scheduled_at_ms: at_ms,
        status: "upcoming".to_string(),
        schedule_summary: "매일 09:00".to_string(),
        ..Default::default()
    }
}

fn build_pane(
    fx: &mut FixtureCx,
    has_bots: bool,
    error: Option<&str>,
    view_mode: ScheduleViewMode,
    resp: ScheduleCalendarResponse,
) -> GalleryView {
    build_pane_in(fx, NaraDisplayLang::Ko, has_bots, error, view_mode, resp)
}

fn build_pane_in(
    fx: &mut FixtureCx,
    lang: NaraDisplayLang,
    has_bots: bool,
    error: Option<&str>,
    view_mode: ScheduleViewMode,
    resp: ScheduleCalendarResponse,
) -> GalleryView {
    let theme = fx.theme;
    let today = CivilDate::new(2026, 12, 8);
    let err = error.map(str::to_string);
    let entity = fx.app.new(|cx| {
        let mut pane = SchedulePane::new(cx, noop_callbacks());
        pane.display_lang = lang;
        pane.set_theme(theme, cx);
        pane.set_has_bots(has_bots, cx);
        pane.seed_preview_calendar(today, today, 540, view_mode, resp, cx);
        if let Some(err) = err {
            pane.seed_preview_load_failure(err, cx);
        }
        pane
    });
    Box::new(move || div().size_full().child(entity.clone()).into_any_element())
}

fn typical(fx: &mut FixtureCx) -> GalleryView {
    build_pane(
        fx,
        true,
        None,
        ScheduleViewMode::Week,
        ScheduleCalendarResponse {
            timezone: "Asia/Seoul".to_string(),
            routines: vec![routine(
                "r1",
                "PM 봇",
                "아침 스탠드업 요약",
                "active",
                BASE_UTC_MS,
            )],
            occurrences: vec![occ(
                "occ-1",
                "r1",
                "PM 봇",
                "아침 스탠드업 요약",
                BASE_UTC_MS,
                "completed",
            )],
            upcoming: vec![upcoming(
                "r1",
                "PM 봇",
                "아침 스탠드업 요약",
                BASE_UTC_MS + 86_400_000,
            )],
            ..Default::default()
        },
    )
}

fn empty(fx: &mut FixtureCx) -> GalleryView {
    build_pane(
        fx,
        false,
        None,
        ScheduleViewMode::Week,
        ScheduleCalendarResponse {
            timezone: "Asia/Seoul".to_string(),
            ..Default::default()
        },
    )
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
        true,
        None,
        ScheduleViewMode::Week,
        ScheduleCalendarResponse {
            timezone: "Asia/Seoul".to_string(),
            routines: vec![
                routine("r1", "PM 봇", "아침 스탠드업 요약", "active", BASE_UTC_MS),
                routine(
                    "r2",
                    "QA 봇",
                    "야간 빌드 점검",
                    "active",
                    BASE_UTC_MS + 3_600_000,
                ),
                routine(
                    "r3",
                    "보안 봇",
                    "의존성 취약점 감사",
                    "paused",
                    BASE_UTC_MS + 7_200_000,
                ),
            ],
            occurrences: vec![
                occ(
                    "o1",
                    "r1",
                    "PM 봇",
                    "아침 스탠드업 요약",
                    BASE_UTC_MS,
                    "completed",
                ),
                occ(
                    "o2",
                    "r2",
                    "QA 봇",
                    "야간 빌드 점검",
                    BASE_UTC_MS + 3_600_000,
                    "running",
                ),
                occ(
                    "o3",
                    "r3",
                    "보안 봇",
                    "의존성 취약점 감사",
                    BASE_UTC_MS + 7_200_000,
                    "failed",
                ),
                occ(
                    "o4",
                    "r1",
                    "PM 봇",
                    "주간 이슈 정리",
                    BASE_UTC_MS + 86_400_000,
                    "upcoming",
                ),
            ],
            upcoming: vec![
                upcoming(
                    "r1",
                    "PM 봇",
                    "아침 스탠드업 요약",
                    BASE_UTC_MS + 86_400_000,
                ),
                upcoming("r2", "QA 봇", "야간 빌드 점검", BASE_UTC_MS + 90_000_000),
            ],
            ..Default::default()
        },
    )
}

fn blocked(fx: &mut FixtureCx) -> GalleryView {
    build_pane(
        fx,
        true,
        Some("캘린더 일정을 불러오지 못했습니다."),
        ScheduleViewMode::Week,
        ScheduleCalendarResponse {
            timezone: "Asia/Seoul".to_string(),
            ..Default::default()
        },
    )
}

fn long_text(fx: &mut FixtureCx) -> GalleryView {
    build_pane(
        fx,
        true,
        None,
        ScheduleViewMode::Day,
        ScheduleCalendarResponse {
            timezone: "Asia/Seoul".to_string(),
            routines: vec![routine(
                "r-long",
                "매우긴봇이름-릴리즈관리담당",
                LONG_TITLE,
                "active",
                BASE_UTC_MS,
            )],
            occurrences: vec![occ(
                "o-long",
                "r-long",
                "매우긴봇이름-릴리즈관리담당",
                LONG_TITLE,
                BASE_UTC_MS,
                "upcoming",
            )],
            upcoming: vec![upcoming(
                "r-long",
                "매우긴봇이름-릴리즈관리담당",
                LONG_TITLE,
                BASE_UTC_MS,
            )],
            ..Default::default()
        },
    )
}
