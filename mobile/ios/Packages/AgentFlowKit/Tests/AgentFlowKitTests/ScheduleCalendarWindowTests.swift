import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

final class ScheduleCalendarWindowTests: XCTestCase {
    private var seoul: Calendar {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = TimeZone(identifier: "Asia/Seoul")!
        return calendar
    }

    private func date(_ year: Int, _ month: Int, _ day: Int, _ hour: Int = 0, _ minute: Int = 0) -> Date {
        seoul.date(from: DateComponents(year: year, month: month, day: day, hour: hour, minute: minute))!
    }

    func testRoutineActionsKeepTheirScopeAndHostRestrictions() {
        for scope: MobileScope? in [nil, .readonly, .standard] {
            for mode: HostMode? in [nil, .normal, .bootHold, .quarantine, .adopting] {
                for stopped in [true, false] {
                    let allowed = scope == .standard && !stopped
                    XCTAssertEqual(
                        MobileBotActionGate.canManageBotRoutines(scope: scope, estopActive: stopped, hostMode: mode),
                        allowed && (mode == nil || mode == .normal || mode == .bootHold)
                    )
                    XCTAssertEqual(
                        MobileBotActionGate.canRunBotRoutineNow(scope: scope, estopActive: stopped, hostMode: mode),
                        allowed && (mode == nil || mode == .normal)
                    )
                }
            }
        }
    }

    func testARunWaitingForThePersonIsNotShownAsAnUnknownState() {
        let occurrence = ScheduleCalendarOccurrence(
            id: "o1", routineId: "r1", botId: "b1", botName: "점검 봇", title: "점검",
            scheduledAtMs: 0, status: "needs_you"
        )
        XCTAssertEqual(occurrence.statusLabel, "확인 필요")
        XCTAssertEqual(occurrence.statusTone, .needs)
    }

    func testNextRunsPreviewForDailyWeekdaysWeeklyAndMonthly() throws {
        let anchor = date(2026, 12, 31, 8, 30)

        let daily = try SchedulePreviewCalculator.nextRuns(
            mode: "daily",
            timeOfDay: "09:00",
            daysOfWeek: nil,
            dayOfMonth: nil,
            customCron: "",
            timezone: "Asia/Seoul",
            from: anchor,
            count: 3
        ).get()
        XCTAssertEqual(
            daily.map { SchedulePreviewCalculator.formatRun($0, timezone: "Asia/Seoul") },
            [
                "2026-12-31 (목) 09:00 Asia/Seoul",
                "2027-01-01 (금) 09:00 Asia/Seoul",
                "2027-01-02 (토) 09:00 Asia/Seoul",
            ]
        )

        let weekdays = try SchedulePreviewCalculator.nextRuns(
            mode: "weekdays",
            timeOfDay: "09:00",
            daysOfWeek: [1, 2, 3, 4, 5],
            dayOfMonth: nil,
            customCron: "",
            timezone: "Asia/Seoul",
            from: anchor,
            count: 3
        ).get()
        XCTAssertEqual(
            weekdays.map { SchedulePreviewCalculator.formatRun($0, timezone: "Asia/Seoul") },
            [
                "2026-12-31 (목) 09:00 Asia/Seoul",
                "2027-01-01 (금) 09:00 Asia/Seoul",
                "2027-01-04 (월) 09:00 Asia/Seoul",
            ]
        )

        let weekly = try SchedulePreviewCalculator.nextRuns(
            mode: "weekly",
            timeOfDay: "22:15",
            daysOfWeek: [0, 3],
            dayOfMonth: nil,
            customCron: "",
            timezone: "Asia/Seoul",
            from: anchor,
            count: 3
        ).get()
        XCTAssertEqual(
            weekly.map { SchedulePreviewCalculator.formatRun($0, timezone: "Asia/Seoul") },
            [
                "2027-01-03 (일) 22:15 Asia/Seoul",
                "2027-01-06 (수) 22:15 Asia/Seoul",
                "2027-01-10 (일) 22:15 Asia/Seoul",
            ]
        )

        let monthly = try SchedulePreviewCalculator.nextRuns(
            mode: "monthly",
            timeOfDay: "10:00",
            daysOfWeek: nil,
            dayOfMonth: 31,
            customCron: "",
            timezone: "Asia/Seoul",
            from: date(2027, 1, 1, 0, 0),
            count: 3
        ).get()
        XCTAssertEqual(
            monthly.map { SchedulePreviewCalculator.formatRun($0, timezone: "Asia/Seoul") },
            [
                "2027-01-31 (일) 10:00 Asia/Seoul",
                "2027-03-31 (수) 10:00 Asia/Seoul",
                "2027-05-31 (월) 10:00 Asia/Seoul",
            ]
        )
    }

    func testNextRunsPreviewRespectsCustomCronAndTimezone() throws {
        var utc = Calendar(identifier: .gregorian)
        utc.timeZone = TimeZone(identifier: "UTC")!
        let anchor = utc.date(from: DateComponents(year: 2026, month: 6, day: 1, hour: 0, minute: 0))!

        let nyRuns = try SchedulePreviewCalculator.nextRuns(
            mode: "custom",
            timeOfDay: "",
            daysOfWeek: nil,
            dayOfMonth: nil,
            customCron: "30 9 * * 7,1",
            timezone: "America/New_York",
            from: anchor,
            count: 3
        ).get()
        XCTAssertEqual(
            nyRuns.map { SchedulePreviewCalculator.formatRun($0, timezone: "America/New_York") },
            [
                "2026-06-01 (월) 09:30 America/New_York",
                "2026-06-07 (일) 09:30 America/New_York",
                "2026-06-08 (월) 09:30 America/New_York",
            ]
        )

        let summerOffset = SchedulePreviewCalculator.tzOffsetMinutes(
            for: "America/New_York",
            at: nyRuns[0]
        )
        XCTAssertEqual(summerOffset, -300)

        let winter = utc.date(from: DateComponents(year: 2026, month: 12, day: 15, hour: 12, minute: 0))!
        XCTAssertEqual(
            SchedulePreviewCalculator.tzOffsetMinutes(for: "America/New_York", at: winter),
            -300
        )

        XCTAssertEqual(
            SchedulePreviewCalculator.serverSupportedTimezone(for: TimeZone(identifier: "Asia/Kolkata")!),
            "UTC+05:30"
        )
        XCTAssertEqual(
            SchedulePreviewCalculator.serverOffsetMinutes(for: "UTC+05:30"),
            330
        )
        XCTAssertNil(SchedulePreviewCalculator.serverOffsetMinutes(for: "Asia/Kolkata"))
    }

    func testNextRunsPreviewRejectsInvalidInputs() {
        let anchor = date(2026, 12, 31, 9, 0)
        XCTAssertEqual(
            SchedulePreviewCalculator.nextRuns(
                mode: "daily",
                timeOfDay: "09:00",
                daysOfWeek: nil,
                dayOfMonth: nil,
                customCron: "",
                timezone: "Invalid/Zone",
                from: anchor
            ),
            .failure(.invalidTimezone("Invalid/Zone"))
        )
        XCTAssertEqual(
            SchedulePreviewCalculator.nextRuns(
                mode: "daily",
                timeOfDay: "25:99",
                daysOfWeek: nil,
                dayOfMonth: nil,
                customCron: "",
                timezone: "Asia/Seoul",
                from: anchor
            ),
            .failure(.invalidTimeOfDay("25:99"))
        )
        XCTAssertEqual(
            SchedulePreviewCalculator.nextRuns(
                mode: "weekly",
                timeOfDay: "09:00",
                daysOfWeek: [],
                dayOfMonth: nil,
                customCron: "",
                timezone: "Asia/Seoul",
                from: anchor
            ),
            .failure(.invalidDaysOfWeek)
        )
        XCTAssertEqual(
            SchedulePreviewCalculator.nextRuns(
                mode: "monthly",
                timeOfDay: "09:00",
                daysOfWeek: nil,
                dayOfMonth: 32,
                customCron: "",
                timezone: "Asia/Seoul",
                from: anchor
            ),
            .failure(.invalidDayOfMonth(32))
        )
        if case .failure(.invalidCron) = SchedulePreviewCalculator.nextRuns(
            mode: "custom",
            timeOfDay: "",
            daysOfWeek: nil,
            dayOfMonth: nil,
            customCron: "0 9 *",
            timezone: "Asia/Seoul",
            from: anchor
        ) {
        } else {
            XCTFail("Expected invalidCron for 3-field cron expression")
        }
        XCTAssertEqual(
            SchedulePreviewCalculator.nextRuns(
                mode: "custom",
                timeOfDay: "",
                daysOfWeek: nil,
                dayOfMonth: nil,
                customCron: "0 9 31 2 *",
                timezone: "Asia/Seoul",
                from: anchor
            ),
            .failure(.noUpcomingRuns)
        )
    }

    func testScheduleDraftMappingAndPausedRegistration() {
        let parsed = ParsedScheduleDraft(
            title: "아침 PR 요약",
            promptMd: "열린 PR을 요약해 주세요.",
            scheduleMode: "monthly",
            timeOfDay: "08:30",
            daysOfWeek: [],
            dayOfMonth: 15,
            cron: "30 8 15 * *",
            timezone: "America/New_York",
            deepDrill: true,
            scheduleSummary: "매월 15일 08:30"
        )
        let draft = ScheduleDraftInput.from(
            draft: parsed,
            botId: "bot-1",
            fallbackTimezone: "Asia/Seoul"
        )
        let createSpec = draft.makeWriteSpec(paused: true)
        XCTAssertEqual(createSpec.title, "아침 PR 요약")
        XCTAssertEqual(createSpec.promptMd, "열린 PR을 요약해 주세요.")
        XCTAssertEqual(createSpec.scheduleMode, "monthly")
        XCTAssertEqual(createSpec.dayOfMonth, 15)
        XCTAssertEqual(createSpec.timeOfDay, "08:30")
        XCTAssertEqual(createSpec.cron, "30 8 15 * *")
        XCTAssertEqual(createSpec.timezone, "America/New_York")
        XCTAssertTrue(createSpec.deepDrill)
        XCTAssertEqual(createSpec.paused, true)

        let existingPaused = BotRoutineSummary(
            routineId: "rt-1",
            botId: "bot-1",
            title: "기존 일정",
            promptMd: "기존 지침",
            state: "paused",
            watchDisabled: true,
            cron: "0 9 * * *",
            timeOfDay: "09:00",
            timezone: "UTC",
            scheduleMode: "daily",
            deepDrill: false
        )
        let editDraft = ScheduleDraftInput.from(routine: existingPaused, fallbackTimezone: "Asia/Seoul")
        let editSpec = editDraft.makeWriteSpec(paused: nil)
        XCTAssertEqual(editSpec.timezone, "UTC")
        XCTAssertNil(editSpec.paused)
    }

    func testScheduleCronPreservesNilModeHandlesNamedTokensAndFixesWeekdayStep() throws {
        let cronOnlyRoutine = BotRoutineSummary(
            routineId: "rt-cron",
            botId: "bot-1",
            title: "기존 cron",
            promptMd: "실행",
            state: "enabled",
            watchDisabled: false,
            cron: "30 9 * * 1,3,5",
            timeOfDay: nil,
            timezone: "Asia/Seoul",
            scheduleMode: nil
        )
        let cronDraft = ScheduleDraftInput.from(routine: cronOnlyRoutine, fallbackTimezone: "UTC")
        XCTAssertEqual(cronDraft.scheduleMode, "custom")
        XCTAssertEqual(cronDraft.cron, "30 9 * * 1,3,5")

        let anchor = date(2026, 12, 28, 0, 0)
        let stepMonWedFriSun = try SchedulePreviewCalculator.nextRuns(
            mode: "custom",
            timeOfDay: "",
            daysOfWeek: nil,
            dayOfMonth: nil,
            customCron: "0 9 * * 1/2",
            timezone: "Asia/Seoul",
            from: anchor,
            count: 4
        ).get()
        XCTAssertEqual(
            stepMonWedFriSun.map { SchedulePreviewCalculator.formatRun($0, timezone: "Asia/Seoul") },
            [
                "2026-12-28 (월) 09:00 Asia/Seoul",
                "2026-12-30 (수) 09:00 Asia/Seoul",
                "2027-01-01 (금) 09:00 Asia/Seoul",
                "2027-01-03 (일) 09:00 Asia/Seoul",
            ]
        )

        let stepFriSun = try SchedulePreviewCalculator.nextRuns(
            mode: "custom",
            timeOfDay: "",
            daysOfWeek: nil,
            dayOfMonth: nil,
            customCron: "0 9 * * 5/2",
            timezone: "Asia/Seoul",
            from: date(2027, 1, 1, 0, 0),
            count: 3
        ).get()
        XCTAssertEqual(
            stepFriSun.map { SchedulePreviewCalculator.formatRun($0, timezone: "Asia/Seoul") },
            [
                "2027-01-01 (금) 09:00 Asia/Seoul",
                "2027-01-03 (일) 09:00 Asia/Seoul",
                "2027-01-08 (금) 09:00 Asia/Seoul",
            ]
        )

        let namedCron = try SchedulePreviewCalculator.nextRuns(
            mode: "custom",
            timeOfDay: "",
            daysOfWeek: nil,
            dayOfMonth: nil,
            customCron: "15 8 * JAN MON-FRI",
            timezone: "Asia/Seoul",
            from: anchor,
            count: 2
        ).get()
        XCTAssertEqual(
            namedCron.map { SchedulePreviewCalculator.formatRun($0, timezone: "Asia/Seoul") },
            [
                "2027-01-01 (금) 08:15 Asia/Seoul",
                "2027-01-04 (월) 08:15 Asia/Seoul",
            ]
        )

        let explicitRangeWithSeven = try SchedulePreviewCalculator.nextRuns(
            mode: "custom",
            timeOfDay: "",
            daysOfWeek: nil,
            dayOfMonth: nil,
            customCron: "0 9 * * 5-7",
            timezone: "Asia/Seoul",
            from: date(2027, 1, 1, 0, 0),
            count: 3
        ).get()
        XCTAssertEqual(
            explicitRangeWithSeven.map { SchedulePreviewCalculator.formatRun($0, timezone: "Asia/Seoul") },
            [
                "2027-01-01 (금) 09:00 Asia/Seoul",
                "2027-01-02 (토) 09:00 Asia/Seoul",
                "2027-01-03 (일) 09:00 Asia/Seoul",
            ]
        )
    }

    func testModeFirstPreviewAndWeeklyWithoutDaysFallback() throws {
        let intervalRoutine = BotRoutineSummary(
            routineId: "rt-int",
            botId: "bot-1",
            title: "주기 실행",
            promptMd: "주기 점검",
            state: "paused",
            watchDisabled: true,
            cron: "0 9 * * *",
            timezone: "Asia/Seoul",
            scheduleMode: "interval"
        )
        XCTAssertEqual(
            SchedulePreviewCalculator.nextRuns(for: intervalRoutine, from: date(2026, 12, 31, 0, 0)),
            .failure(.unsupportedPreviewMode("interval"))
        )

        let offRoutine = BotRoutineSummary(
            routineId: "rt-off",
            botId: "bot-1",
            title: "꺼진 반복",
            promptMd: "대기",
            state: "paused",
            watchDisabled: true,
            cron: "0 9 * * *",
            timezone: "Asia/Seoul",
            scheduleMode: "off"
        )
        XCTAssertEqual(
            SchedulePreviewCalculator.nextRuns(for: offRoutine, from: date(2026, 12, 31, 0, 0)),
            .failure(.nonRecurringMode("off"))
        )

        let firstChatRoutine = BotRoutineSummary(
            routineId: "rt-first",
            botId: "bot-1",
            title: "첫 대화",
            promptMd: "안내",
            state: "paused",
            watchDisabled: true,
            cron: "0 9 * * *",
            timezone: "Asia/Seoul",
            scheduleMode: "first_chat"
        )
        XCTAssertEqual(
            SchedulePreviewCalculator.nextRuns(for: firstChatRoutine, from: date(2026, 12, 31, 0, 0)),
            .failure(.nonRecurringMode("first_chat"))
        )

        let weeklyEmptyDaysNoCron = BotRoutineSummary(
            routineId: "rt-wk",
            botId: "bot-1",
            title: "주간",
            promptMd: "주간 요약",
            state: "paused",
            watchDisabled: true,
            cron: nil,
            timeOfDay: "09:00",
            timezone: "Asia/Seoul",
            scheduleMode: "weekly",
            daysOfWeek: []
        )
        let weeklyFallback = try SchedulePreviewCalculator.nextRuns(
            for: weeklyEmptyDaysNoCron,
            from: date(2027, 1, 2, 0, 0),
            count: 2
        ).get()
        XCTAssertEqual(
            weeklyFallback.map { SchedulePreviewCalculator.formatRun($0, timezone: "Asia/Seoul") },
            [
                "2027-01-04 (월) 09:00 Asia/Seoul",
                "2027-01-05 (화) 09:00 Asia/Seoul",
            ]
        )

        let weeklyEmptyDaysWithCron = BotRoutineSummary(
            routineId: "rt-wk-cron",
            botId: "bot-1",
            title: "주간 cron",
            promptMd: "주간 요약",
            state: "paused",
            watchDisabled: true,
            cron: "0 10 * * 3",
            timeOfDay: "09:00",
            timezone: "Asia/Seoul",
            scheduleMode: "weekly",
            daysOfWeek: []
        )
        let weeklyCronDraft = ScheduleDraftInput.from(routine: weeklyEmptyDaysWithCron, fallbackTimezone: "Asia/Seoul")
        XCTAssertEqual(weeklyCronDraft.scheduleMode, "custom")
        XCTAssertEqual(weeklyCronDraft.cron, "0 10 * * 3")
        let weeklyCronRuns = try SchedulePreviewCalculator.nextRuns(
            for: weeklyEmptyDaysWithCron,
            from: date(2027, 1, 1, 0, 0),
            count: 2
        ).get()
        XCTAssertEqual(
            weeklyCronRuns.map { SchedulePreviewCalculator.formatRun($0, timezone: "Asia/Seoul") },
            [
                "2027-01-06 (수) 10:00 Asia/Seoul",
                "2027-01-13 (수) 10:00 Asia/Seoul",
            ]
        )
    }

    func testNaturalLanguageMergePreservesExistingContentAndDeepDrill() {
        let existing = ScheduleDraftInput(
            title: "기존 제목",
            botId: "bot-1",
            promptMd: "사용자가 작성한 긴 작업 지침",
            scheduleMode: "daily",
            timeOfDay: "22:00",
            timezone: "Asia/Seoul",
            deepDrill: true
        )
        let parsed = ParsedScheduleDraft(
            title: "덮어쓰면 안 되는 제목",
            promptMd: "평일 오전 9시",
            scheduleMode: "weekdays",
            timeOfDay: "09:00",
            daysOfWeek: [1, 2, 3, 4, 5],
            cron: "0 9 * * 1-5",
            timezone: "America/New_York",
            deepDrill: false,
            scheduleSummary: "평일 09:00"
        )
        let (merged, preserved) = existing.mergingNaturalLanguageDraft(
            parsed,
            fallbackTimezone: "Asia/Seoul",
            preserveExistingContent: false,
            preserveDeepDrill: false
        )
        XCTAssertTrue(preserved)
        XCTAssertEqual(merged.title, "기존 제목")
        XCTAssertEqual(merged.promptMd, "사용자가 작성한 긴 작업 지침")
        XCTAssertTrue(merged.deepDrill)
        XCTAssertEqual(merged.scheduleMode, "weekdays")
        XCTAssertEqual(merged.timeOfDay, "09:00")
        XCTAssertEqual(merged.timezone, "America/New_York")

        let tokyoDraft = ScheduleDraftInput(
            title: "도쿄 일정",
            botId: "bot-1",
            promptMd: "아침 보고",
            scheduleMode: "daily",
            timeOfDay: "09:00",
            timezone: "Asia/Tokyo",
            deepDrill: false
        )
        let seoulParsed = ParsedScheduleDraft(
            title: "기본 서울 라벨",
            promptMd: "매일 오전 9시",
            scheduleMode: "daily",
            timeOfDay: "09:00",
            cron: "0 9 * * *",
            timezone: "Asia/Seoul",
            deepDrill: false
        )
        let (tokyoMerged, _) = tokyoDraft.mergingNaturalLanguageDraft(
            seoulParsed,
            fallbackTimezone: "Asia/Tokyo",
            preserveExistingContent: true,
            preserveDeepDrill: true
        )
        XCTAssertEqual(tokyoMerged.timezone, "Asia/Tokyo")

        let macMonthlyCronOnly = BotRoutineSummary(
            routineId: "rt-mac-monthly",
            botId: "bot-1",
            title: "월간 보고",
            promptMd: "보고서 작성",
            state: "paused",
            watchDisabled: true,
            cron: "30 8 15 * *",
            timeOfDay: nil,
            timezone: "UTC+05:30",
            scheduleMode: "monthly",
            dayOfMonth: nil,
            deepDrill: true
        )
        let monthlyDraft = ScheduleDraftInput.from(routine: macMonthlyCronOnly, fallbackTimezone: "")
        XCTAssertEqual(monthlyDraft.timeOfDay, "08:30")
        XCTAssertEqual(monthlyDraft.dayOfMonth, 15)
        XCTAssertEqual(monthlyDraft.timezone, "UTC+05:30")
        let preservingInterval = monthlyDraft.makePreservingWriteSpec(for: macMonthlyCronOnly, paused: nil, omitDeepDrill: true)
        XCTAssertEqual(preservingInterval.timezone, "UTC+05:30")
        XCTAssertTrue(preservingInterval.omitScheduleFields)
        XCTAssertTrue(preservingInterval.omitTimezone)
        XCTAssertTrue(preservingInterval.omitDeepDrill)
        XCTAssertNil(preservingInterval.paused)
    }

    func testUnsupportedExistingTimezoneAllowsTitleOnlyEditButBlocksTimeChangeAndNewSchedule() {
        let kolkataRoutine = BotRoutineSummary(
            routineId: "rt-kolkata",
            botId: "bot-1",
            title: "인도 시간 일정",
            promptMd: "기존 지침",
            state: "paused",
            watchDisabled: true,
            cron: "30 8 * * *",
            timeOfDay: "08:30",
            timezone: "Asia/Kolkata",
            scheduleMode: "daily",
            deepDrill: false
        )
        let preview = SchedulePreviewCalculator.nextRuns(
            for: kolkataRoutine,
            fallbackTimezone: "Asia/Seoul",
            from: date(2026, 12, 31, 0, 0)
        )
        XCTAssertEqual(preview, .failure(.invalidTimezone("Asia/Kolkata")))

        let draft = ScheduleDraftInput.from(routine: kolkataRoutine, fallbackTimezone: "")
        XCTAssertEqual(draft.timezone, "Asia/Kolkata")
        XCTAssertTrue(
            SchedulePreviewCalculator.canSaveDraft(
                isEditing: true,
                isPreservingUnsupportedMode: false,
                scheduleChanged: false,
                timezoneChanged: false,
                previewResult: preview
            )
        )
        XCTAssertFalse(
            SchedulePreviewCalculator.canSaveDraft(
                isEditing: true,
                isPreservingUnsupportedMode: false,
                scheduleChanged: true,
                timezoneChanged: false,
                previewResult: preview
            )
        )
        XCTAssertFalse(
            SchedulePreviewCalculator.canSaveDraft(
                isEditing: false,
                isPreservingUnsupportedMode: false,
                scheduleChanged: false,
                timezoneChanged: false,
                previewResult: preview
            )
        )
    }

    func testScheduleEmptyActionCopyReflectsDraftAndPausedCreation() {
        let canCreate = ScheduleEmptyAction(canManage: true, hasBots: true)
        XCTAssertTrue(canCreate.canCreate)
        XCTAssertEqual(canCreate.title, "새 일정 만들기")
        XCTAssertTrue(canCreate.detail.contains("일시정지"))

        let readOnly = ScheduleEmptyAction(canManage: false, hasBots: true)
        XCTAssertFalse(readOnly.canCreate)
        XCTAssertEqual(readOnly.title, "새로고침")
    }

    func testCanonicalIanaTimezonesDeviceProposalAndDstDetection() {
        XCTAssertEqual(SchedulePreviewCalculator.canonicalTimezone("Asia/Calcutta"), "Asia/Kolkata")
        XCTAssertEqual(SchedulePreviewCalculator.canonicalTimezone("Asia/Saigon"), "Asia/Ho_Chi_Minh")
        XCTAssertEqual(SchedulePreviewCalculator.canonicalTimezone("Europe/Kiev"), "Europe/Kyiv")
        XCTAssertEqual(SchedulePreviewCalculator.canonicalTimezone("Etc/UTC"), "UTC")
        XCTAssertNil(SchedulePreviewCalculator.canonicalTimezone("Not/A_Zone"))

        XCTAssertEqual(SchedulePreviewCalculator.deviceLocalTimezone(for: TimeZone(identifier: "Asia/Calcutta")!), "Asia/Kolkata")
        XCTAssertEqual(SchedulePreviewCalculator.deviceLocalTimezone(for: TimeZone(identifier: "America/New_York")!), "America/New_York")
        XCTAssertEqual(SchedulePreviewCalculator.featuredTimezones.first?.id, "Asia/Seoul")
        XCTAssertEqual(SchedulePreviewCalculator.featuredTimezones.first?.label, "한국 시간(서울)")

        let zones = SchedulePreviewCalculator.localSelectableTimezones(including: ["Asia/Calcutta", "Pacific/Auckland"])
        XCTAssertEqual(zones.first, "Asia/Seoul")
        XCTAssertTrue(zones.contains("Asia/Kolkata"))
        XCTAssertTrue(zones.contains("Pacific/Auckland"))

        let ref = date(2026, 1, 15, 0, 0)
        XCTAssertFalse(SchedulePreviewCalculator.observesDST(timezone: "Asia/Seoul", referenceDate: ref))
        XCTAssertFalse(SchedulePreviewCalculator.observesDST(timezone: "UTC", referenceDate: ref))
        XCTAssertFalse(SchedulePreviewCalculator.observesDST(timezone: "Asia/Kolkata", referenceDate: ref))
        XCTAssertTrue(SchedulePreviewCalculator.observesDST(timezone: "America/New_York", referenceDate: ref))
        XCTAssertTrue(SchedulePreviewCalculator.observesDST(timezone: "Europe/London", referenceDate: ref))
    }

    func testPreviewRequestPlanBuildsMinimalPayloadAndPreservesLegacyAndNonTimedModes() {
        let daily = ScheduleDraftInput(
            title: "아침 보고",
            botId: "bot-1",
            promptMd: "할 일 원문",
            scheduleMode: "daily",
            timeOfDay: "9:00",
            timezone: "Asia/Calcutta",
            timezoneRule: "local"
        )
        guard case .request(let dailyReq) = daily.buildPreviewRequest() else {
            return XCTFail("Expected daily preview request")
        }
        XCTAssertEqual(dailyReq.timezoneRule, "local")
        XCTAssertEqual(dailyReq.timezone, "Asia/Kolkata")
        XCTAssertEqual(dailyReq.scheduleMode, "daily")
        XCTAssertEqual(dailyReq.timeOfDay, "09:00")
        XCTAssertNil(dailyReq.daysOfWeek)
        XCTAssertNil(dailyReq.dayOfMonth)
        XCTAssertNil(dailyReq.intervalMinutes)
        XCTAssertNil(dailyReq.intervalHours)
        XCTAssertNil(dailyReq.cron)

        let weekly = ScheduleDraftInput(
            scheduleMode: "weekly",
            timeOfDay: "10:15",
            daysOfWeek: [3, 1],
            timezone: "Asia/Seoul",
            timezoneRule: "local"
        )
        guard case .request(let weeklyReq) = weekly.buildPreviewRequest() else {
            return XCTFail("Expected weekly preview request")
        }
        XCTAssertEqual(weeklyReq.daysOfWeek, ["1", "3"])
        XCTAssertNil(weeklyReq.dayOfMonth)

        let intervalMinutes = ScheduleDraftInput(
            scheduleMode: "interval",
            intervalValue: 30,
            intervalUnit: "minutes",
            timezone: "Asia/Seoul",
            timezoneRule: "local"
        )
        guard case .request(let minReq) = intervalMinutes.buildPreviewRequest() else {
            return XCTFail("Expected interval minutes preview request")
        }
        XCTAssertEqual(minReq.intervalMinutes, 30)
        XCTAssertNil(minReq.intervalHours)
        XCTAssertNil(minReq.timeOfDay)
        XCTAssertNil(minReq.cron)

        let intervalHours = ScheduleDraftInput(
            scheduleMode: "interval",
            intervalValue: 2,
            intervalUnit: "hours",
            timezone: "Asia/Seoul",
            timezoneRule: "local"
        )
        guard case .request(let hourReq) = intervalHours.buildPreviewRequest() else {
            return XCTFail("Expected interval hours preview request")
        }
        XCTAssertEqual(hourReq.intervalHours, 2)
        XCTAssertNil(hourReq.intervalMinutes)

        let invalidInterval = ScheduleDraftInput(
            scheduleMode: "interval",
            intervalValue: 25,
            intervalUnit: "hours",
            timezone: "Asia/Seoul",
            timezoneRule: "local"
        )
        if case .invalid(.invalidInterval) = invalidInterval.buildPreviewRequest() {
        } else {
            XCTFail("Expected invalidInterval for 25 hours")
        }

        let custom = ScheduleDraftInput(
            scheduleMode: "custom",
            cron: "*/15 2 * * *",
            timezone: "America/New_York",
            timezoneRule: "local"
        )
        guard case .request(let customReq) = custom.buildPreviewRequest() else {
            return XCTFail("Expected custom cron preview request")
        }
        XCTAssertEqual(customReq.cron, "*/15 2 * * *")
        XCTAssertNil(customReq.timeOfDay)

        let legacyRoutine = BotRoutineSummary(
            routineId: "rt-legacy",
            botId: "bot-1",
            title: "구형 예약",
            promptMd: "유지",
            state: "enabled",
            watchDisabled: false,
            cron: "0 9 * * *",
            timeOfDay: "09:00",
            timezone: "Asia/Seoul",
            timezoneRule: nil,
            scheduleMode: "daily"
        )
        XCTAssertEqual(legacyRoutine.effectiveTimezoneRule, "legacy")
        XCTAssertFalse(legacyRoutine.isExplicitLocalTimezoneRule)
        let legacyDraft = ScheduleDraftInput.from(routine: legacyRoutine, fallbackTimezone: "UTC")
        XCTAssertEqual(legacyDraft.timezoneRule, "legacy")
        XCTAssertEqual(legacyDraft.buildPreviewRequest(), .legacyKept)
        let keepLegacySpec = legacyDraft.makeWriteSpec(
            paused: nil,
            omitScheduleFields: true,
            omitTimezone: true,
            omitTimezoneRule: true,
            omitDeepDrill: true
        )
        XCTAssertNil(keepLegacySpec.timezoneRule)
        XCTAssertTrue(keepLegacySpec.omitTimezoneRule)

        let offDraft = ScheduleDraftInput(scheduleMode: "off", timezone: "Asia/Seoul", timezoneRule: "local")
        XCTAssertEqual(offDraft.buildPreviewRequest(), .hidden)
        let firstChatDraft = ScheduleDraftInput(scheduleMode: "first_chat", timezone: "Asia/Seoul", timezoneRule: "local")
        XCTAssertEqual(firstChatDraft.buildPreviewRequest(), .hidden)
    }

    func testPreviewCoordinatorDeduplicatesAndDropsStaleOrOfflineResponses() {
        var coordinator = SchedulePreviewCoordinator()
        let reqA = SchedulePreviewRequest(timezone: "Asia/Seoul", scheduleMode: "daily", timeOfDay: "09:00")
        let reqB = SchedulePreviewRequest(timezone: "Asia/Kolkata", scheduleMode: "daily", timeOfDay: "09:00")

        let first = coordinator.prepare(
            plan: .request(reqA),
            hostContextKey: "host-a",
            targetKey: "new",
            isOnline: true,
            canPreview: true,
            forbiddenReason: nil
        )
        XCTAssertNotNil(first)
        XCTAssertEqual(coordinator.state, .loading)

        let dupWhileLoading = coordinator.prepare(
            plan: .request(reqA),
            hostContextKey: "host-a",
            targetKey: "new",
            isOnline: true,
            canPreview: true,
            forbiddenReason: nil
        )
        XCTAssertNil(dupWhileLoading)

        let second = coordinator.prepare(
            plan: .request(reqB),
            hostContextKey: "host-a",
            targetKey: "new",
            isOnline: true,
            canPreview: true,
            forbiddenReason: nil
        )
        XCTAssertNotNil(second)
        XCTAssertNil(coordinator.state.confirmedNextRunsMs)

        let staleAccepted = coordinator.completeSuccess(
            response: SchedulePreviewResponse(timezoneRule: "local", timezone: "Asia/Seoul", nextRunsMs: [100, 200, 300]),
            key: first!.key,
            generation: first!.generation
        )
        XCTAssertFalse(staleAccepted)
        XCTAssertEqual(coordinator.state, .loading)

        let freshAccepted = coordinator.completeSuccess(
            response: SchedulePreviewResponse(timezoneRule: "local", timezone: "Asia/Kolkata", nextRunsMs: [1000, 2000, 3000]),
            key: second!.key,
            generation: second!.generation
        )
        XCTAssertTrue(freshAccepted)
        XCTAssertEqual(coordinator.state, .loaded(timezone: "Asia/Kolkata", nextRunsMs: [1000, 2000, 3000]))

        let dupAfterLoaded = coordinator.prepare(
            plan: .request(reqB),
            hostContextKey: "host-a",
            targetKey: "new",
            isOnline: true,
            canPreview: true,
            forbiddenReason: nil
        )
        XCTAssertNil(dupAfterLoaded)

        let switchedHost = coordinator.prepare(
            plan: .request(reqB),
            hostContextKey: "host-b",
            targetKey: "new",
            isOnline: true,
            canPreview: true,
            forbiddenReason: nil
        )
        XCTAssertNotNil(switchedHost)
        XCTAssertNil(coordinator.state.confirmedNextRunsMs)

        coordinator.reset()
        XCTAssertEqual(coordinator.state, .hidden)
        XCTAssertFalse(
            coordinator.completeSuccess(
                response: SchedulePreviewResponse(timezoneRule: "local", timezone: "Asia/Kolkata", nextRunsMs: [4000]),
                key: switchedHost!.key,
                generation: switchedHost!.generation
            )
        )

        XCTAssertNil(
            coordinator.prepare(
                plan: .request(reqA),
                hostContextKey: "host-b",
                targetKey: "new",
                isOnline: false,
                canPreview: true,
                forbiddenReason: nil
            )
        )
        XCTAssertEqual(coordinator.state, .offline)

        let unsupportedTicket = coordinator.prepare(
            plan: .request(reqA),
            hostContextKey: "host-b",
            targetKey: "new",
            isOnline: true,
            canPreview: true,
            forbiddenReason: nil
        )
        XCTAssertTrue(
            coordinator.completeFailure(
                error: DomainError.serverRefused(code: "preview_unsupported", message: "미지원"),
                key: unsupportedTicket!.key,
                generation: unsupportedTicket!.generation
            )
        )
        XCTAssertEqual(coordinator.state, .unsupportedServer)
        XCTAssertNil(coordinator.state.confirmedNextRunsMs)

        XCTAssertEqual(
            SchedulePreviewState.from(error: DomainError.serverRefused(code: "mobile_readonly", message: "readonly")),
            .forbidden(UserFacingCopy.refusalMessageKo(code: "mobile_readonly", fallback: "readonly"))
        )
        XCTAssertFalse(SchedulePreviewResponse(timezoneRule: "local", timezone: "UTC", nextRunsMs: [100, 100]).isValid(for: "UTC"))
        XCTAssertFalse(SchedulePreviewResponse(timezoneRule: "local", timezone: "UTC", nextRunsMs: [1, 2, 3, 4]).isValid(for: "UTC"))
        XCTAssertFalse(SchedulePreviewResponse(timezoneRule: "legacy", timezone: "UTC", nextRunsMs: [1, 2]).isValid(for: "UTC"))
        XCTAssertFalse(SchedulePreviewResponse(timezoneRule: "local", timezone: "Asia/Seoul", nextRunsMs: [1, 2]).isValid(for: "UTC"))
    }
}
