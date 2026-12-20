import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

final class ScheduleCalendarWindowTests: XCTestCase {
    func testEmptyActionOnlySuggestsCreationWhenTheButtonIsUsable() {
        let scopes: [MobileScope?] = [nil, .readonly, .standard]
        let modes: [HostMode?] = [nil, .normal, .bootHold, .quarantine, .adopting]
        for scope in scopes {
            for mode in modes {
                for halted in [true, false] {
                    let allowed = MobileBotActionGate.canManageBotRoutines(
                        scope: scope,
                        estopActive: halted,
                        hostMode: mode
                    )
                    for hasBots in [true, false] {
                        let action = ScheduleEmptyAction(canManage: allowed, hasBots: hasBots)
                        let create = scope == .standard && !halted && mode != .quarantine && mode != .adopting && hasBots
                        XCTAssertEqual(action.canCreate, create)
                        XCTAssertEqual(action.title, create ? "새 스케줄 만들기" : "새로고침")
                        XCTAssertEqual(action.detail.contains("입력창"), create)
                        XCTAssertEqual(action.detail.contains("+ 추가"), create)
                        XCTAssertEqual(action.detail.contains("새로고침"), !create)
                    }
                }
            }
        }
    }

    private var seoul: Calendar {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = TimeZone(identifier: "Asia/Seoul")!
        return calendar
    }

    private func date(_ year: Int, _ month: Int, _ day: Int, _ hour: Int = 0, _ minute: Int = 0) -> Date {
        seoul.date(from: DateComponents(year: year, month: month, day: day, hour: hour, minute: minute))!
    }

    func testTimeHelpDistinguishesDeviceQueryAndEachReservationZone() {
        let snapshot = ScheduleCalendarSnapshot(timezone: "UTC+09:00", routines: [
            BotRoutineSummary(routineId: "a", botName: "팀", title: "주간 요약", timezone: "America/New_York"),
            BotRoutineSummary(routineId: "b", botName: "팀", title: "공지", timezone: "UTC"),
            BotRoutineSummary(routineId: "c", title: "마감", timezone: nil)
        ], occurrences: [])
        let text = snapshot.timeBasisDescription(calendar: seoul)
        XCTAssertTrue(text.contains("달력의 날짜와 실행 시각"))
        XCTAssertTrue(text.contains("Asia/Seoul"))
        XCTAssertTrue(text.contains("UTC+09:00"))
        XCTAssertTrue(text.contains("팀 · 주간 요약 — America/New_York"))
        XCTAssertTrue(text.contains("팀 · 공지 — UTC"))
        XCTAssertTrue(text.contains("마감 — 시간대 미확인"))
    }

    func testTimeHelpWithoutCalendarOrQueryZoneUsesOnlyKnownValues() {
        let routine = BotRoutineSummary(routineId: "x", title: "요약", timezone: "  ")
        for queryZone in ["", " \t\n"] {
            let snapshot = ScheduleCalendarSnapshot(timezone: queryZone, routines: [routine])
            let text = snapshot.timeBasisDescription(calendar: seoul)
            XCTAssertTrue(text.contains("다음 실행 시각"))
            XCTAssertTrue(text.contains("Asia/Seoul"))
            XCTAssertTrue(text.contains("요약 — 시간대 미확인"))
            XCTAssertFalse(text.contains("달력"))
            XCTAssertFalse(text.contains("일정 조회 기준"))
        }
    }

    func testSwitchingRangesPreservesDeviceDayAcrossTimeZonesAndClockChanges() throws {
        for zone in ["Asia/Seoul", "America/New_York", "Pacific/Auckland"] {
            var calendar = Calendar(identifier: .gregorian)
            calendar.timeZone = try XCTUnwrap(TimeZone(identifier: zone))
            for instant in [date(2026, 3, 8, 18), date(2026, 11, 1, 16), date(2027, 1, 1)] {
                for start in ScheduleCalendarRange.allCases {
                    let source = ScheduleCalendarWindow(range: start, containing: instant, calendar: calendar)
                    for end in ScheduleCalendarRange.allCases {
                        let result = source.switching(to: end, calendar: calendar)
                        XCTAssertEqual(result.range, end)
                        XCTAssertEqual(result.selectedDay, calendar.startOfDay(for: instant))
                        XCTAssertTrue(result.contains(instant))
                        XCTAssertFalse(result.contains(result.end))
                    }
                }
            }
        }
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

    func testWeekWindowStartsMondayAndSpansSevenDays() {
        let window = ScheduleCalendarWindow(range: .week, containing: date(2026, 12, 12, 15, 30), calendar: seoul)
        XCTAssertEqual(window.start, date(2026, 12, 7))
        XCTAssertEqual(window.end, date(2026, 12, 14))
        XCTAssertEqual(window.selectedDay, date(2026, 12, 12))
        XCTAssertEqual(window.days(calendar: seoul).count, 7)
        XCTAssertEqual(window.title(calendar: seoul), "2026년 12월 7일 – 12월 13일")
        XCTAssertEqual(window.endMs - window.startMs, 7 * 86_400_000)
    }

    func testSundayBelongsToPrecedingMondayWeek() {
        let window = ScheduleCalendarWindow(range: .week, containing: date(2026, 12, 13, 23, 59), calendar: seoul)
        XCTAssertEqual(window.start, date(2026, 12, 7))
    }

    func testWeekAcrossYearShowsBothYears() {
        let window = ScheduleCalendarWindow(range: .week, containing: date(2027, 1, 1), calendar: seoul)
        XCTAssertEqual(window.start, date(2026, 12, 28))
        XCTAssertEqual(window.title(calendar: seoul), "2026년 12월 28일 – 2027년 1월 3일")
    }

    func testDayAndMonthWindows() {
        let day = ScheduleCalendarWindow(range: .day, containing: date(2026, 12, 12, 9), calendar: seoul)
        XCTAssertEqual(day.start, date(2026, 12, 12))
        XCTAssertEqual(day.end, date(2026, 12, 13))
        XCTAssertEqual(day.title(calendar: seoul), "2026년 12월 12일 (토)")

        let month = ScheduleCalendarWindow(range: .month, containing: date(2026, 12, 12), calendar: seoul)
        XCTAssertEqual(month.start, date(2026, 12, 1))
        XCTAssertEqual(month.end, date(2027, 1, 1))
        XCTAssertEqual(month.title(calendar: seoul), "2026년 12월")
        XCTAssertLessThanOrEqual(month.endMs - month.startMs, 62 * 86_400_000)
    }

    func testMonthGridPadsToMondayFirstWeeks() {
        let month = ScheduleCalendarWindow(range: .month, containing: date(2026, 12, 12), calendar: seoul)
        let grid = month.monthGrid(calendar: seoul)
        XCTAssertEqual(grid.count % 7, 0)
        XCTAssertEqual(grid.prefix(1).compactMap { $0 }.count, 0)
        XCTAssertEqual(grid[1], date(2026, 12, 1))
        XCTAssertEqual(grid.compactMap { $0 }.count, 31)
    }

    func testShiftKeepsRangeAndSelectingKeepsWeek() {
        let week = ScheduleCalendarWindow(range: .week, containing: date(2026, 12, 12), calendar: seoul)
        XCTAssertEqual(week.shifted(by: 1, calendar: seoul).start, date(2026, 12, 14))
        XCTAssertEqual(week.shifted(by: -1, calendar: seoul).start, date(2026, 11, 30))
        let picked = week.selecting(date(2026, 12, 9), calendar: seoul)
        XCTAssertEqual(picked.loadKey, week.loadKey)
        XCTAssertEqual(picked.selectedDay, date(2026, 12, 9))

        let month = week.switching(to: .month, calendar: seoul)
        XCTAssertEqual(month.selectedDay, date(2026, 12, 12))
        XCTAssertEqual(month.shifted(by: 1, calendar: seoul).start, date(2027, 1, 1))
        XCTAssertNotEqual(month.loadKey, week.loadKey)
    }

    func testOccurrenceFilteringByWindowAndDay() {
        func occ(_ id: String, _ at: Date, _ status: String = "upcoming") -> ScheduleCalendarOccurrence {
            ScheduleCalendarOccurrence(
                id: id, routineId: id, botId: "bot", botName: "봇", title: id,
                scheduledAtMs: Int64(at.timeIntervalSince1970 * 1000), status: status
            )
        }
        let items = [
            occ("late", date(2026, 12, 12, 16, 30)),
            occ("early", date(2026, 12, 12, 9)),
            occ("next-week", date(2026, 12, 14, 9)),
            occ("paused", date(2026, 12, 10, 9), "paused"),
        ]
        let week = ScheduleCalendarWindow(range: .week, containing: date(2026, 12, 12), calendar: seoul)
        XCTAssertEqual(week.occurrencesInWindow(items).map(\.id), ["paused", "early", "late"])
        XCTAssertEqual(week.occurrences(items, on: date(2026, 12, 12), calendar: seoul).map(\.id), ["early", "late"])
        XCTAssertEqual(items[3].statusTone, .needs)
        XCTAssertEqual(items[0].statusLabel, "예정")
    }

    func testEmptySelectedDayDoesNotHideOtherDaysWithRuns() {
        let window = ScheduleCalendarWindow(range: .month, containing: date(2026, 12, 17), calendar: seoul)
        let tomorrow = ScheduleCalendarOccurrence(
            id: "next", routineId: "daily", botId: "bot", botName: "봇", title: "요약",
            scheduledAtMs: Int64(date(2026, 12, 18, 9).timeIntervalSince1970 * 1000), status: "upcoming"
        )
        XCTAssertTrue(window.occurrences([tomorrow], on: window.selectedDay, calendar: seoul).isEmpty)
        XCTAssertEqual(window.emptyListTitle(for: [tomorrow]), ScheduleCalendarRange.day.emptyTitle)
        XCTAssertEqual(window.emptyListTitle(for: []), ScheduleCalendarRange.month.emptyTitle)
        let nextMonth = window.shifted(by: 1, calendar: seoul)
        XCTAssertEqual(nextMonth.emptyListTitle(for: [tomorrow]), ScheduleCalendarRange.month.emptyTitle)
    }

    func testEmptyTitlesDifferByRange() {
        XCTAssertEqual(Set(ScheduleCalendarRange.allCases.map(\.emptyTitle)).count, 3)
        XCTAssertEqual(ScheduleCalendarRange.allCases.map(\.label), ["일간", "주간", "월간"])
    }

    func testPauseThisBotNoticeNamesOnlyTargetBot() {
        XCTAssertEqual(UserFacingCopy.pauseThisBotScopeNotice(botName: "딥 드릴"), "딥 드릴에만 적용합니다. 다른 봇은 그대로 작동합니다.")
        XCTAssertEqual(UserFacingCopy.pauseThisBotScopeNotice(botName: "  "), "이 봇에만 적용합니다. 다른 봇은 그대로 작동합니다.")
    }
}
