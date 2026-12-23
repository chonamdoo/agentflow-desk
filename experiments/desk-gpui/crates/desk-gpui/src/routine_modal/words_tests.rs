use super::*;

fn read(value: serde_json::Value) -> ScheduleWords {
    serde_json::from_value(value).expect("server shape")
}

#[test]
fn the_server_reading_fills_the_same_schedule() {
    for (mode, time, day, cron, summary, note) in [
        (
            "daily",
            Some("09:00"),
            None,
            "0 9 * * *",
            "매일 09:00",
            "매일 09:00에 맞춰",
        ),
        (
            "weekdays",
            Some("18:00"),
            None,
            "0 18 * * 1-5",
            "평일 18:00",
            "평일 18:00에 맞춰",
        ),
        (
            "weekly",
            Some("14:00"),
            None,
            "0 14 * * 3",
            "매주 수 14:00",
            "매주 수 14:00에 맞춰",
        ),
        (
            "monthly",
            Some("10:00"),
            Some(1),
            "0 10 1 * *",
            "매월 1일 10:00",
            "매월 1일 10:00에 맞춰",
        ),
        (
            "monthly",
            Some("10:00"),
            Some(31),
            "0 10 31 * *",
            "매월 31일 10:00",
            "매월 31일 10:00에 맞춰",
        ),
        (
            "custom",
            None,
            None,
            "*/15 * * * *",
            "*/15 * * * *",
            "Cron 식으로",
        ),
    ] {
        let mut state = RoutineModalState {
            bot_id: "bot".to_string(),
            ..Default::default()
        };
        let filled = state
            .fill(read(serde_json::json!({
                "title": "배포 상태 확인",
                "promptMd": "배포 상태를 확인해 줘",
                "scheduleMode": mode,
                "scheduleSummary": summary,
                "cron": cron,
                "timeOfDay": time,
                "dayOfMonth": day,
                "relativeMinutes": null
            })))
            .expect("fill the form");
        assert!(filled.contains(note), "{filled}");
        assert_eq!(
            state
                .preview_cron()
                .expect("cron")
                .replace("1,2,3,4,5", "1-5"),
            cron
        );
        let Ok(RoutineSavePayload::Create { request, .. }) = state.build_payload() else {
            panic!("the filled form must be ready to create");
        };
        assert_eq!(request.title, "배포 상태 확인");
        assert_eq!(request.prompt_md.as_deref(), Some("배포 상태를 확인해 줘"));
    }
}

#[test]
fn a_one_time_request_does_not_become_a_daily_schedule() {
    let mut state = RoutineModalState::default();
    let before = state.schedule_arg_composer.text().to_string();
    let refused = state.fill(read(serde_json::json!({
        "title": "알려 줘",
        "promptMd": "30분 뒤에 알려 줘",
        "scheduleMode": "daily",
        "scheduleSummary": "매일 14:26",
        "cron": "26 14 * * *",
        "timeOfDay": "14:26",
        "relativeMinutes": 30
    })));
    assert_eq!(refused, Err(ONLY_ONCE.to_string()));
    assert_eq!(state.schedule_arg_composer.text(), before);
    assert!(state.title_composer.text().is_empty());
}

#[test]
fn tab_reaches_the_words_only_when_making_a_new_schedule() {
    let mut state = RoutineModalState::default();
    assert_eq!(state.next_field(true), RoutineField::Words);
    state.active_field = RoutineField::ScheduleArg;
    assert_eq!(state.next_field(false), RoutineField::Words);
    state.quiet_hours_enabled = true;
    assert_eq!(state.next_field(false), RoutineField::QuietStart);
    state.editing_routine_id = Some("routine".to_string());
    state.active_field = RoutineField::QuietEnd;
    assert_eq!(state.next_field(false), RoutineField::Title);
}
