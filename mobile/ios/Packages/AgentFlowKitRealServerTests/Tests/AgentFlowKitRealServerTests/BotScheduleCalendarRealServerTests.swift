@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

#if os(macOS)
final class BotScheduleCalendarRealServerTests: XCTestCase {
    private func repoRoot() -> URL {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<7 { url.deleteLastPathComponent() }
        return url
    }

    private static func post(_ server: RealAfDeskServerHandle, _ path: String, _ body: [String: Any]) async throws {
        var req = URLRequest(url: server.baseURL.appendingPathComponent(path))
        req.httpMethod = "POST"
        req.setValue("Bearer \(server.token)", forHTTPHeaderField: "Authorization")
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.httpBody = try JSONSerialization.data(withJSONObject: body)
        let (data, response) = try await URLSession.shared.data(for: req)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        XCTAssertLessThan(status, 300, "POST \(path) HTTP \(status): \(String(data: data, encoding: .utf8) ?? "")")
    }

    private var seoul: Calendar {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = TimeZone(identifier: "Asia/Seoul")!
        return calendar
    }

    func testWeekDayMonthWindowsAndSingleBotPauseOnRealServer() async throws {
        guard let bin = ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"]?
            .trimmingCharacters(in: .whitespacesAndNewlines),
              FileManager.default.isExecutableFile(atPath: bin) else {
            return XCTFail("AFDESK_SERVER_BIN must point to an executable af-desk-server binary")
        }
        let server = try RealAfDeskServerHandle.start(
            serverBinPath: bin,
            migrationsDir: repoRoot().appendingPathComponent("server-rs/crates/af-desk-db/migrations", isDirectory: true)
        )
        let profileStore = RemoteProfileStore(tokenStore: RealServerTokenStore())
        let profile = RemoteHostProfile(id: server.baseURL.absoluteString, label: "Schedule872", baseURL: server.baseURL, scope: .standard)
        var caught: Error?
        do {
            try await profileStore.saveProfile(profile, bearerToken: server.token)
            _ = try await profileStore.selectProfile(id: profile.id)
            try await Self.post(server, "/api/setup/complete", [:])
            for (botId, slug, name) in [("bot-drill", "drill", "딥 드릴"), ("bot-morning", "morning", "아침 점검")] {
                try await Self.post(server, "/api/bots", [
                    "botId": botId, "slug": slug, "displayName": name, "role": "일정", "kind": "assistant", "autonomyLevel": 1
                ])
            }
            let repo = LiveAgentFlowRepository(apiClient: AgentFlowAPIClient(), profileStore: profileStore, signer: RealServerStubSigner())
            let daily = try await repo.createBotRoutine(botId: "bot-drill", spec: RoutineWriteSpec(
                title: "주간 요약", promptMd: "요약", scheduleMode: "daily", timeOfDay: "09:00", timezone: "Asia/Seoul"
            ))
            let weekly = try await repo.createBotRoutine(botId: "bot-morning", spec: RoutineWriteSpec(
                title: "아침 점검", promptMd: "점검", scheduleMode: "weekly", timeOfDay: "08:00", daysOfWeek: [3], timezone: "Asia/Seoul"
            ))

            let calendar = seoul
            let nextWeek = ScheduleCalendarWindow(range: .week, containing: Date(), calendar: calendar).shifted(by: 1, calendar: calendar)
            let week = try await repo.fetchScheduleCalendar(tzOffsetMinutes: 540, startMs: nextWeek.startMs, endMs: nextWeek.endMs)
            let inWeek = nextWeek.occurrencesInWindow(week.occurrences)
            XCTAssertEqual(inWeek.count, week.occurrences.count, "server returned occurrences outside the requested week")
            XCTAssertEqual(inWeek.filter { $0.routineId == daily.routineId }.count, 7)
            let wednesday = inWeek.filter { $0.routineId == weekly.routineId }
            XCTAssertEqual(wednesday.count, 1)
            XCTAssertEqual(wednesday.first.map { ScheduleCalendarWindow.weekdayLabel(of: $0.scheduledAt, calendar: calendar) }, "수")
            XCTAssertEqual(wednesday.first.map { calendar.component(.hour, from: $0.scheduledAt) }, 8)
            XCTAssertTrue(inWeek.allSatisfy { $0.statusLabel == "예정" })

            let day = nextWeek.selecting(try XCTUnwrap(wednesday.first).scheduledAt, calendar: calendar).switching(to: .day, calendar: calendar)
            let dayCal = try await repo.fetchScheduleCalendar(tzOffsetMinutes: 540, startMs: day.startMs, endMs: day.endMs)
            XCTAssertEqual(Set(dayCal.occurrences.map(\.routineId)), [daily.routineId, weekly.routineId])

            let month = nextWeek.switching(to: .month, calendar: calendar).shifted(by: 1, calendar: calendar)
            let monthCal = try await repo.fetchScheduleCalendar(tzOffsetMinutes: 540, startMs: month.startMs, endMs: month.endMs)
            let monthDays = month.days(calendar: calendar).count
            XCTAssertEqual(monthCal.occurrences.filter { $0.routineId == daily.routineId }.count, monthDays)
            XCTAssertTrue(monthCal.occurrences.allSatisfy { month.contains($0.scheduledAt) })

            _ = try await repo.toggleBotRoutine(botId: "bot-drill", routineId: daily.routineId, paused: true)
            let held = try await repo.fetchScheduleCalendar(tzOffsetMinutes: 540, startMs: nextWeek.startMs, endMs: nextWeek.endMs)
            let heldDaily = held.occurrences.filter { $0.routineId == daily.routineId }
            XCTAssertEqual(heldDaily.count, 7)
            XCTAssertTrue(heldDaily.allSatisfy(\.isPaused))
            XCTAssertTrue(held.occurrences.filter { $0.routineId == weekly.routineId }.allSatisfy { !$0.isPaused })
            XCTAssertFalse(held.upcoming.contains { $0.routineId == daily.routineId })
            _ = try await repo.toggleBotRoutine(botId: "bot-drill", routineId: daily.routineId, paused: false)
            let resumed = try await repo.fetchScheduleCalendar(tzOffsetMinutes: 540, startMs: nextWeek.startMs, endMs: nextWeek.endMs)
            XCTAssertTrue(resumed.occurrences.filter { $0.routineId == daily.routineId }.allSatisfy { !$0.isPaused })

            let paused = try await repo.toggleBotState(botId: "bot-drill", active: false)
            XCTAssertEqual(paused.state, .paused)
            let roster = try await repo.fetchBots()
            XCTAssertEqual(roster.first { $0.id == "bot-drill" }?.state, .paused)
            XCTAssertNotEqual(roster.first { $0.id == "bot-morning" }?.state, .paused)
            let afterPause = try await repo.fetchScheduleCalendar(tzOffsetMinutes: 540, startMs: nextWeek.startMs, endMs: nextWeek.endMs)
            XCTAssertEqual(afterPause.occurrences.filter { $0.routineId == weekly.routineId && !$0.isPaused }.count, 1)
            print("SCHEDULE872 week=\(inWeek.count) day=\(dayCal.occurrences.count) month=\(monthCal.occurrences.count) held=\(heldDaily.count) roster=\(roster.map { "\($0.id):\($0.state.rawValue)" })")
        } catch {
            caught = error
        }
        await server.stop()
        try? await profileStore.deleteProfile(id: profile.id)
        if let caught { throw caught }
    }

    func testDraftParsePausedCreateEditPreservesStateAndNonPresetModesOnRealServer() async throws {
        guard let bin = ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"]?
            .trimmingCharacters(in: .whitespacesAndNewlines),
              FileManager.default.isExecutableFile(atPath: bin) else {
            return XCTFail("AFDESK_SERVER_BIN must point to an executable af-desk-server binary")
        }
        let server = try RealAfDeskServerHandle.start(
            serverBinPath: bin,
            migrationsDir: repoRoot().appendingPathComponent("server-rs/crates/af-desk-db/migrations", isDirectory: true)
        )
        let profileStore = RemoteProfileStore(tokenStore: RealServerTokenStore())
        let profile = RemoteHostProfile(id: server.baseURL.absoluteString, label: "Schedule4375", baseURL: server.baseURL, scope: .standard)
        var caught: Error?
        do {
            try await profileStore.saveProfile(profile, bearerToken: server.token)
            _ = try await profileStore.selectProfile(id: profile.id)
            try await Self.post(server, "/api/setup/complete", [:])
            for (botId, slug, name) in [("bot-sched-a", "sched-a", "일정 봇 A"), ("bot-sched-b", "sched-b", "일정 봇 B")] {
                try await Self.post(server, "/api/bots", [
                    "botId": botId, "slug": slug, "displayName": name, "role": "일정", "kind": "assistant", "autonomyLevel": 1
                ])
            }
            let repo = LiveAgentFlowRepository(apiClient: AgentFlowAPIClient(), profileStore: profileStore, signer: RealServerStubSigner())
            let parsed = try await repo.parseNaturalLanguageSchedule(text: "평일 오전 9시 PR 요약", tzOffsetMinutes: -300)
            XCTAssertEqual(parsed.timezone, "America/New_York")
            let beforeCreate = try await repo.fetchScheduleCalendar(tzOffsetMinutes: -300)
            XCTAssertTrue(beforeCreate.routines.isEmpty)

            let draft = ScheduleDraftInput.from(draft: parsed, botId: "bot-sched-a", fallbackTimezone: "America/New_York")
            let created = try await repo.createBotRoutine(botId: "bot-sched-a", spec: draft.makeWriteSpec(paused: true))
            XCTAssertTrue(created.isPaused)
            let peer = try await repo.createBotRoutine(botId: "bot-sched-b", spec: RoutineWriteSpec(
                title: "타 봇 활성 일정", promptMd: "유지", scheduleMode: "daily", timeOfDay: "10:00", timezone: "Asia/Seoul", paused: false
            ))
            XCTAssertFalse(peer.isPaused)

            let calAfterCreate = try await repo.fetchScheduleCalendar(tzOffsetMinutes: -300)
            XCTAssertEqual(calAfterCreate.routines.first { $0.routineId == created.routineId }?.isPaused, true)
            XCTAssertEqual(calAfterCreate.routines.first { $0.routineId == created.routineId }?.timezone, "America/New_York")
            XCTAssertFalse(calAfterCreate.upcoming.contains { $0.routineId == created.routineId })

            let enabled = try await repo.toggleBotRoutine(botId: "bot-sched-a", routineId: created.routineId, paused: false)
            XCTAssertFalse(enabled.isPaused)
            var editDraft = ScheduleDraftInput.from(routine: created, fallbackTimezone: "America/New_York")
            editDraft.title = "평일 오전 9시 PR 요약(수정)"
            let editedWhileEnabled = try await repo.updateBotRoutine(
                botId: "bot-sched-a",
                routineId: created.routineId,
                spec: editDraft.makeWriteSpec(paused: nil)
            )
            XCTAssertFalse(editedWhileEnabled.isPaused)
            XCTAssertEqual(editedWhileEnabled.title, "평일 오전 9시 PR 요약(수정)")

            let pausedAgain = try await repo.toggleBotRoutine(botId: "bot-sched-a", routineId: created.routineId, paused: true)
            XCTAssertTrue(pausedAgain.isPaused)
            editDraft.promptMd = "수정된 지침"
            let editedWhilePaused = try await repo.updateBotRoutine(
                botId: "bot-sched-a",
                routineId: created.routineId,
                spec: editDraft.makeWriteSpec(paused: nil)
            )
            XCTAssertTrue(editedWhilePaused.isPaused)
            XCTAssertEqual(editedWhilePaused.promptMd, "수정된 지침")

            let calFinal = try await repo.fetchScheduleCalendar(tzOffsetMinutes: -300)
            XCTAssertEqual(calFinal.routines.first { $0.routineId == peer.routineId }?.isPaused, false)

            try await Self.post(server, "/api/bots/bot-sched-a/routines", [
                "routineId": "rt-interval",
                "title": "주기 작업",
                "promptMd": "처음 지침",
                "scheduleMode": "interval",
                "intervalMinutes": 30,
                "cron": "0 9 * * *",
                "paused": true
            ])
            try await Self.post(server, "/api/bots/bot-sched-a/routines", [
                "routineId": "rt-off",
                "title": "비활성 반복",
                "promptMd": "대기",
                "scheduleMode": "off",
                "cron": "0 9 * * *",
                "paused": true
            ])
            let calNonPreset = try await repo.fetchScheduleCalendar(tzOffsetMinutes: 540)
            let intervalRoutine = try XCTUnwrap(calNonPreset.routines.first { $0.routineId == "bot-sched-a:rt-interval" })
            XCTAssertEqual(intervalRoutine.scheduleMode, "interval")
            XCTAssertEqual(SchedulePreviewCalculator.nextRuns(for: intervalRoutine), .failure(.unsupportedPreviewMode("interval")))

            let offRoutine = try XCTUnwrap(calNonPreset.routines.first { $0.routineId == "bot-sched-a:rt-off" })
            XCTAssertEqual(SchedulePreviewCalculator.nextRuns(for: offRoutine), .failure(.nonRecurringMode("off")))

            var intervalDraft = ScheduleDraftInput.from(routine: intervalRoutine, fallbackTimezone: "Asia/Seoul")
            intervalDraft.title = "주기 작업(제목 수정)"
            intervalDraft.promptMd = "수정된 주기 지침"
            let updatedInterval = try await repo.updateBotRoutine(
                botId: "bot-sched-a",
                routineId: intervalRoutine.routineId,
                spec: intervalDraft.makePreservingWriteSpec(for: intervalRoutine, paused: nil)
            )
            XCTAssertEqual(updatedInterval.scheduleMode, "interval")
            XCTAssertEqual(updatedInterval.title, "주기 작업(제목 수정)")
            XCTAssertTrue(updatedInterval.isPaused)

            try await Self.post(server, "/api/bots/bot-sched-a/routines", [
                "routineId": "rt-string-days",
                "title": "문자열 요일 주간 일정",
                "promptMd": "주간 점검",
                "scheduleMode": "weekly",
                "daysOfWeek": ["mon", "wed", "fri"],
                "timeOfDay": "09:15",
                "timezone": "Asia/Seoul",
                "paused": true
            ])
            try await Self.post(server, "/api/bots/bot-sched-a/routines", [
                "routineId": "rt-mac-monthly",
                "title": "월 15일 보고",
                "promptMd": "월간 보고서",
                "scheduleMode": "monthly",
                "cron": "30 8 15 * *",
                "timezone": "UTC+05:30",
                "paused": true
            ])
            let calCompat = try await repo.fetchScheduleCalendar(tzOffsetMinutes: 540)
            let stringDaysRoutine = try XCTUnwrap(calCompat.routines.first { $0.routineId == "bot-sched-a:rt-string-days" })
            XCTAssertEqual(stringDaysRoutine.daysOfWeek, [1, 3, 5])

            let macMonthly = try XCTUnwrap(calCompat.routines.first { $0.routineId == "bot-sched-a:rt-mac-monthly" })
            var macMonthlyDraft = ScheduleDraftInput.from(routine: macMonthly, fallbackTimezone: "")
            XCTAssertEqual(macMonthlyDraft.timeOfDay, "08:30")
            XCTAssertEqual(macMonthlyDraft.dayOfMonth, 15)
            XCTAssertEqual(macMonthlyDraft.timezone, "UTC+05:30")
            macMonthlyDraft.title = "월 15일 보고(제목만 수정)"
            let macMonthlyUpdated = try await repo.updateBotRoutine(
                botId: "bot-sched-a",
                routineId: macMonthly.routineId,
                spec: macMonthlyDraft.makeWriteSpec(
                    paused: nil,
                    omitScheduleFields: true,
                    omitTimezone: true,
                    omitDeepDrill: true
                )
            )
            XCTAssertEqual(macMonthlyUpdated.title, "월 15일 보고(제목만 수정)")
            XCTAssertEqual(macMonthlyUpdated.botId, "bot-sched-a")
            XCTAssertEqual(macMonthlyUpdated.scheduleMode, "monthly")
            XCTAssertEqual(macMonthlyUpdated.cron, "30 8 15 * *")
            XCTAssertEqual(macMonthlyUpdated.timezone, "UTC+05:30")
            XCTAssertTrue(macMonthlyUpdated.isPaused)

            try await Self.post(server, "/api/bots/bot-sched-a/routines", [
                "routineId": "rt-dow-step",
                "title": "요일 간격 테스트",
                "promptMd": "간격 점검",
                "scheduleMode": "custom",
                "cron": "0 9 * * 5/2",
                "timezone": "Asia/Seoul",
                "paused": false
            ])
            var kst = Calendar(identifier: .gregorian)
            kst.timeZone = TimeZone(secondsFromGMT: 540 * 60)!
            let nextWeek = ScheduleCalendarWindow(range: .week, containing: Date(), calendar: kst).shifted(by: 1, calendar: kst)
            let calStep = try await repo.fetchScheduleCalendar(tzOffsetMinutes: 540, startMs: nextWeek.startMs, endMs: nextWeek.endMs)
            let stepWeekdays = Set(calStep.occurrences.filter { $0.routineId == "bot-sched-a:rt-dow-step" }.map { kst.component(.weekday, from: $0.scheduledAt) })
            XCTAssertEqual(stepWeekdays, [1, 6])

            try await Self.post(server, "/api/bots/bot-sched-a/routines", [
                "routineId": "rt-kolkata-daily",
                "title": "인도 시간 매일 일정",
                "promptMd": "매일 확인",
                "scheduleMode": "daily",
                "timeOfDay": "08:30",
                "timezone": "Asia/Kolkata",
                "paused": true
            ])
            let calKolkata = try await repo.fetchScheduleCalendar(tzOffsetMinutes: 540)
            let kolkataRoutine = try XCTUnwrap(calKolkata.routines.first { $0.routineId == "bot-sched-a:rt-kolkata-daily" })
            XCTAssertEqual(kolkataRoutine.timezone, "Asia/Kolkata")
            let kolkataPreview = SchedulePreviewCalculator.nextRuns(for: kolkataRoutine, fallbackTimezone: "Asia/Seoul")
            XCTAssertEqual(kolkataPreview, .failure(.invalidTimezone("Asia/Kolkata")))
            XCTAssertTrue(
                SchedulePreviewCalculator.canSaveDraft(
                    isEditing: true,
                    isPreservingUnsupportedMode: false,
                    scheduleChanged: false,
                    timezoneChanged: false,
                    previewResult: kolkataPreview
                )
            )
            var kolkataDraft = ScheduleDraftInput.from(routine: kolkataRoutine, fallbackTimezone: "")
            kolkataDraft.title = "인도 시간 매일 일정(제목만 수정)"
            let kolkataUpdated = try await repo.updateBotRoutine(
                botId: "bot-sched-a",
                routineId: kolkataRoutine.routineId,
                spec: kolkataDraft.makeWriteSpec(
                    paused: nil,
                    omitScheduleFields: true,
                    omitTimezone: true,
                    omitDeepDrill: true
                )
            )
            XCTAssertEqual(kolkataUpdated.title, "인도 시간 매일 일정(제목만 수정)")
            XCTAssertEqual(kolkataUpdated.timezone, "Asia/Kolkata")
            XCTAssertEqual(kolkataUpdated.timeOfDay, "08:30")
            XCTAssertEqual(kolkataUpdated.scheduleMode, "daily")
            XCTAssertTrue(kolkataUpdated.isPaused)
        } catch {
            caught = error
        }
        await server.stop()
        try? await profileStore.deleteProfile(id: profile.id)
        if let caught { throw caught }
    }
}
#endif
