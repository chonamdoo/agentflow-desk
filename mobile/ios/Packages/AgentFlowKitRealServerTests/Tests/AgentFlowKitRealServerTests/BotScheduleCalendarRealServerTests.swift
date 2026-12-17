@testable import AgentFlowData
import AgentFlowDomain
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
}
#endif
