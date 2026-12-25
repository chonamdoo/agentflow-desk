@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Factory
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

    private static func clearSavedComputers() {
        for key in ["agentflow.remote.profiles.v1", "agentflow.remote.activeProfileId.v1"] {
            UserDefaults.standard.removeObject(forKey: key)
        }
    }

    private static func resetDependencies() {
        Container.shared.manager.reset()
        Scope.singleton.reset()
    }

    @MainActor
    private func wait(_ message: String, _ condition: @MainActor () async throws -> Bool) async throws {
        for _ in 0..<300 {
            if try await condition() { return }
            try await Task.sleep(for: .milliseconds(50))
        }
        XCTFail("기다렸지만 바뀌지 않았습니다: \(message)")
    }

    @MainActor
    func testTwoDevicesSyncArchivedSessionAndBotRoutineViaRealtimeAndReadChannelTickets() async throws {
        guard let bin = ProcessInfo.processInfo.environment["AFDESK_SERVER_BIN"]?
            .trimmingCharacters(in: .whitespacesAndNewlines),
              FileManager.default.isExecutableFile(atPath: bin) else {
            return XCTFail("AFDESK_SERVER_BIN must point to an executable af-desk-server binary")
        }
        let workDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("af-ios-3372-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: workDir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: workDir) }
        Self.clearSavedComputers()
        defer {
            Self.resetDependencies()
            Self.clearSavedComputers()
        }
        let server = try RealAfDeskServerHandle.start(
            serverBinPath: bin,
            migrationsDir: repoRoot().appendingPathComponent("server-rs/crates/af-desk-db/migrations", isDirectory: true)
        )
        var profilesA: RemoteProfileStore?
        var profileA: RemoteHostProfile?
        var profilesB: RemoteProfileStore?
        var profileB: RemoteHostProfile?
        var wsTask: Task<Void, Never>?
        var caught: Error?
        do {
            try await Self.post(server, "/api/setup/complete", [:])
            let (projStatus, projBody) = try await SubagentStopRealServerTests.requestJSON(
                method: "POST", url: server.baseURL.appendingPathComponent("/api/projects"),
                token: server.token, body: ["name": "실시간 시험", "path": workDir.path]
            )
            XCTAssertTrue((200..<300).contains(projStatus), "\(projBody)")
            let projectId = try XCTUnwrap((projBody["project"] as? [String: Any])?["id"] as? String ?? projBody["id"] as? String)
            let (sessStatus, sessBody) = try await SubagentStopRealServerTests.requestJSON(
                method: "POST", url: server.baseURL.appendingPathComponent("/api/sessions"),
                token: server.token, body: [
                    "projectId": projectId, "cwd": workDir.path, "title": "보관 시험",
                    "provider": "claude", "role": "agent", "autonomy": "supervised"
                ]
            )
            XCTAssertTrue((200..<300).contains(sessStatus), "\(sessBody)")
            let sessionId = try XCTUnwrap((sessBody["session"] as? [String: Any])?["id"] as? String ?? sessBody["id"] as? String)
            for (botId, slug, name) in [("bot-rt", "rt", "실시간 봇"), ("bot-warmup", "warmup", "준비 봇")] {
                try await Self.post(server, "/api/bots", [
                    "botId": botId, "slug": slug, "displayName": name, "role": "점검", "kind": "assistant", "autonomyLevel": 1
                ])
            }

            let tokenA = try await SubagentStopRealServerTests.pairMobileToken(
                baseURL: server.baseURL, ownerToken: server.token, scope: "mobile:standard", deviceName: "iOS A"
            )
            let apiA = AgentFlowAPIClient(connectionIdStore: RealtimeConnectionIdStore())
            let storeA = RemoteProfileStore(tokenStore: RealServerTokenStore(), apiClient: apiA)
            let hostA = RemoteHostProfile(id: "dev-a-\(server.baseURL.absoluteString)", label: "A", baseURL: server.baseURL, scope: .standard)
            try await storeA.saveProfile(hostA, bearerToken: tokenA)
            _ = try await storeA.selectProfile(id: hostA.id)
            profilesA = storeA
            profileA = hostA
            let repoA = LiveAgentFlowRepository(apiClient: apiA, profileStore: storeA, signer: RealServerStubSigner())
            let wave3A = LiveWave3ParityClient(api: apiA, profileStore: storeA)

            Self.clearSavedComputers()
            let tokenB = try await SubagentStopRealServerTests.pairMobileToken(
                baseURL: server.baseURL, ownerToken: server.token, scope: "mobile:standard", deviceName: "iOS B"
            )
            let apiB = AgentFlowAPIClient(connectionIdStore: RealtimeConnectionIdStore())
            let storeB = RemoteProfileStore(tokenStore: RealServerTokenStore(), apiClient: apiB)
            let hostB = RemoteHostProfile(id: "dev-b-\(server.baseURL.absoluteString)", label: "B", baseURL: server.baseURL, scope: .standard)
            try await storeB.saveProfile(hostB, bearerToken: tokenB)
            _ = try await storeB.selectProfile(id: hostB.id)
            profilesB = storeB
            profileB = hostB
            let repoB = LiveAgentFlowRepository(apiClient: apiB, profileStore: storeB, signer: RealServerStubSigner())
            let wave3B = LiveWave3ParityClient(api: apiB, profileStore: storeB)

            Self.resetDependencies()
            Container.shared.apiClient.register { apiB }
            Container.shared.remoteProfileStore.register { storeB }
            Container.shared.biometricSigner.register { RealServerStubSigner() }
            let storesB = AppStores(receivesSystemNotifications: false)
            storesB.connection.send(.load)
            try await wait("둘째 기기 연결") { storesB.connection.state.activeProfile?.id == hostB.id }

            wsTask = Task {
                for await event in storesB.roomRealtimeClient.streamWorkspaceEvents() {
                    if Task.isCancelled { break }
                    storesB.handleWorkspaceRealtimeEvent(event)
                }
            }

            let warmup = try await repoA.createBotRoutine(botId: "bot-warmup", spec: RoutineWriteSpec(
                title: "연결 확인", promptMd: "확인", scheduleMode: "daily", timeOfDay: "07:00", timezone: "Asia/Seoul"
            ))
            var warmupPaused = false
            var attempts = 0
            try await wait("실시간 구독 연결") {
                if storesB.realtimeSignals.snapshot.scheduleAnyToken > 0 { return true }
                if attempts % 10 == 0 {
                    warmupPaused.toggle()
                    _ = try await repoA.toggleBotRoutine(botId: "bot-warmup", routineId: warmup.routineId, paused: warmupPaused)
                }
                attempts += 1
                return false
            }

            storesB.projects.send(.load)
            try await wait("둘째 기기 대화 목록") {
                storesB.projects.state.projects.first { $0.id == projectId }?.sessions.contains { $0.id == sessionId } == true
            }

            let target = try await repoA.createBotRoutine(botId: "bot-rt", spec: RoutineWriteSpec(
                title: "실시간 점검", promptMd: "점검", scheduleMode: "daily", timeOfDay: "09:00", timezone: "Asia/Seoul"
            ))
            try await wait("봇 예약 생성 소식") {
                (storesB.realtimeSignals.snapshot.scheduleByBotId["bot-rt"] ?? 0) > 0
            }
            let tokenBeforePause = storesB.realtimeSignals.snapshot.scheduleByBotId["bot-rt"] ?? 0

            let archived = try await wave3A.archiveSession(id: sessionId)
            XCTAssertTrue(archived.session.isArchived)
            try await wait("대화 보관 실시간 반영") {
                storesB.projects.state.projects.first { $0.id == projectId }?.sessions.contains { $0.id == sessionId } == false
            }
            let (sessGetStatus, sessGetBody) = try await SubagentStopRealServerTests.requestJSON(
                method: "GET", url: server.baseURL.appendingPathComponent("/api/sessions/\(sessionId)"), token: server.token, body: nil
            )
            XCTAssertEqual(sessGetStatus, 200)
            let serverSession = try XCTUnwrap(sessGetBody["session"] as? [String: Any])
            XCTAssertFalse(((serverSession["archivedAt"] as? String) ?? "").isEmpty)

            _ = try await repoA.toggleBotRoutine(botId: "bot-rt", routineId: target.routineId, paused: true)
            try await wait("봇 예약 변경 실시간 반영") {
                (storesB.realtimeSignals.snapshot.scheduleByBotId["bot-rt"] ?? 0) > tokenBeforePause
            }
            let calendar = seoul
            let nextWeek = ScheduleCalendarWindow(range: .week, containing: Date(), calendar: calendar).shifted(by: 1, calendar: calendar)
            let scheduleB = try await repoB.fetchScheduleCalendar(tzOffsetMinutes: 540, startMs: nextWeek.startMs, endMs: nextWeek.endMs)
            let pausedRows = scheduleB.occurrences.filter { $0.routineId == target.routineId }
            XCTAssertEqual(pausedRows.count, 7)
            XCTAssertTrue(pausedRows.allSatisfy(\.isPaused))

            let (reqStatus, reqBody) = try await SubagentStopRealServerTests.requestJSON(
                method: "POST", url: server.baseURL.appendingPathComponent("/api/channels/pairings/request"),
                token: server.token, body: [
                    "provider": "telegram", "senderId": "tg-owner", "displayName": "Owner TG",
                    "requestedScopes": ["action:approve"]
                ]
            )
            XCTAssertEqual(reqStatus, 201, "\(reqBody)")
            let pairingId = try XCTUnwrap(reqBody["pairingId"] as? String)
            let code = try XCTUnwrap(reqBody["confirmationCode"] as? String)
            let (confStatus, confBody) = try await SubagentStopRealServerTests.requestJSON(
                method: "POST", url: server.baseURL.appendingPathComponent("/api/channels/pairings/confirm"),
                token: server.token, body: ["pairingId": pairingId, "confirmationCode": code, "confirmedHuman": true]
            )
            XCTAssertEqual(confStatus, 200, "\(confBody)")
            let recordId = try XCTUnwrap(confBody["id"] as? String)
            let (tktStatus, tktBody) = try await SubagentStopRealServerTests.requestJSON(
                method: "POST", url: server.baseURL.appendingPathComponent("/api/channels/tickets"),
                token: server.token, body: [
                    "recordId": recordId, "provider": "telegram", "channelId": "chat-1",
                    "project": projectId, "run": "run-tkt", "actionKey": "act-approve", "op": "approve"
                ]
            )
            XCTAssertEqual(tktStatus, 201, "\(tktBody)")
            let serverTicket = try XCTUnwrap(tktBody["ticket"] as? [String: Any])
            let expectedActionId = try XCTUnwrap(serverTicket["actionId"] as? String)
            let (listStatus, listBody) = try await SubagentStopRealServerTests.requestJSON(
                method: "GET", url: server.baseURL.appendingPathComponent("/api/channels/tickets"),
                token: server.token, body: nil
            )
            XCTAssertEqual(listStatus, 200)
            let serverTickets = try XCTUnwrap(listBody["tickets"] as? [[String: Any]])
            let phoneTickets = try await wave3B.fetchChannelTickets()
            XCTAssertEqual(phoneTickets.count, serverTickets.count)
            let matched = try XCTUnwrap(phoneTickets.first { $0.actionId == expectedActionId })
            XCTAssertEqual(matched.recordId, recordId)
            XCTAssertEqual(matched.provider, "telegram")
            XCTAssertEqual(matched.channelId, "chat-1")
            XCTAssertEqual(matched.project, projectId)
            XCTAssertEqual(matched.run, "run-tkt")
            XCTAssertEqual(matched.actionKey, "act-approve")
            XCTAssertEqual(matched.op, "approve")
            XCTAssertFalse(matched.isConsumed)
            XCTAssertNil(matched.consumedAt)
        } catch {
            caught = error
        }
        wsTask?.cancel()
        await server.stop()
        if let profilesA, let profileA { try? await profilesA.deleteProfile(id: profileA.id) }
        if let profilesB, let profileB { try? await profilesB.deleteProfile(id: profileB.id) }
        if let caught { throw caught }
    }
}
#endif
