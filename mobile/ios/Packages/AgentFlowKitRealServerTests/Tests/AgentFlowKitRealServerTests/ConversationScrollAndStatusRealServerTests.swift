#if os(macOS)
@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

@MainActor
final class ConversationScrollAndStatusRealServerTests: XCTestCase {
    private func repoRootFromTestFile() -> URL {
        URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
            .deletingLastPathComponent()
    }

    private static func requestJSON(
        method: String,
        url: URL,
        token: String?,
        body: [String: Any]?
    ) async throws -> (Int, [String: Any]) {
        var req = URLRequest(url: url)
        req.httpMethod = method
        if let token {
            req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        }
        if let body {
            req.setValue("application/json", forHTTPHeaderField: "Content-Type")
            req.httpBody = try JSONSerialization.data(withJSONObject: body)
        }
        let (data, response) = try await URLSession.shared.data(for: req)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        let obj = (try? JSONSerialization.jsonObject(with: data) as? [String: Any]) ?? [:]
        return (status, obj)
    }

    private static func sql(_ dbURL: URL, _ statement: String) throws {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/usr/bin/sqlite3")
        process.arguments = ["-bail", "-cmd", ".timeout 10000", dbURL.path, statement]
        try process.run()
        process.waitUntilExit()
        XCTAssertEqual(process.terminationStatus, 0, statement)
    }

    private func wait(_ message: String, _ condition: () -> Bool) async throws {
        let limit = Date().addingTimeInterval(15)
        while Date() < limit {
            if condition() { return }
            try await Task.sleep(for: .milliseconds(50))
        }
        XCTFail("기다렸지만 바뀌지 않았습니다: \(message)")
    }

    private func waitForTurns(baseURL: URL, token: String, sessionId: String, count: Int) async throws {
        let limit = Date().addingTimeInterval(30)
        while Date() < limit {
            let (_, body) = try await Self.requestJSON(
                method: "GET",
                url: baseURL.appendingPathComponent("/api/sessions/\(sessionId)"),
                token: token,
                body: nil
            )
            let done = (body["turns"] as? [[String: Any]] ?? []).filter { $0["completedAt"] is String }
            if done.count >= count { return }
            try await Task.sleep(for: .milliseconds(50))
        }
        XCTFail("턴 \(count)개가 끝나지 않았습니다")
    }

    func testRealServerConversationLoadOlderMessagesReconnectAndDraftPreservation() async throws {
        let env = ProcessInfo.processInfo.environment
        guard let rawServerBin = (env["AFDESK_SERVER_BIN"] ?? env["AF_DESK_SERVER_BIN"])?
            .trimmingCharacters(in: .whitespacesAndNewlines),
              !rawServerBin.isEmpty,
              FileManager.default.isExecutableFile(atPath: rawServerBin) else {
            return XCTFail("AFDESK_SERVER_BIN or AF_DESK_SERVER_BIN must point to an executable af-desk-server binary")
        }

        let server = try RealAfDeskServerHandle.start(
            serverBinPath: rawServerBin,
            migrationsDir: repoRootFromTestFile()
                .appendingPathComponent("server-rs/crates/af-desk-db/migrations", isDirectory: true)
        )
        let profiles = RemoteProfileStore(tokenStore: RealServerTokenStore())
        let liveProfile = RemoteHostProfile(
            id: "live-\(server.baseURL.absoluteString)",
            label: "LiveDesk",
            baseURL: server.baseURL,
            scope: .standard
        )
        let offlineProfile = RemoteHostProfile(
            id: "offline-\(UUID().uuidString)",
            label: "OfflineDesk",
            baseURL: URL(string: "http://127.0.0.1:1")!,
            scope: .standard
        )
        var caught: Error?
        do {
            let (setupStatus, _) = try await Self.requestJSON(
                method: "POST",
                url: server.baseURL.appendingPathComponent("/api/setup/complete"),
                token: server.token,
                body: [:]
            )
            XCTAssertLessThan(setupStatus, 300)

            let (pairStatus, pairBody) = try await Self.requestJSON(
                method: "POST",
                url: server.baseURL.appendingPathComponent("/api/network/mobile-pair"),
                token: server.token,
                body: ["allowLoopback": true, "scope": MobileScope.standard.rawValue]
            )
            XCTAssertEqual(pairStatus, 200)
            let code = try XCTUnwrap(pairBody["code"] as? String)
            let (exchangeStatus, exchangeBody) = try await Self.requestJSON(
                method: "POST",
                url: server.baseURL.appendingPathComponent("/api/auth/pair/exchange"),
                token: nil,
                body: ["code": code, "scope": MobileScope.standard.rawValue, "deviceName": "iOS ScrollStatus", "platform": "ios"]
            )
            XCTAssertEqual(exchangeStatus, 200)
            let token = try XCTUnwrap(exchangeBody["sessionToken"] as? String)

            try await profiles.saveProfile(liveProfile, bearerToken: token)
            try await profiles.saveProfile(offlineProfile, bearerToken: token)
            _ = try await profiles.selectProfile(id: liveProfile.id)
            let repository = LiveAgentFlowRepository(
                apiClient: AgentFlowAPIClient(),
                profileStore: profiles,
                signer: RealServerStubSigner()
            )

            let projectDir = server.rootDir.appendingPathComponent("scroll-status-project", isDirectory: true)
            try FileManager.default.createDirectory(at: projectDir, withIntermediateDirectories: true)
            try "# scroll status\n".write(to: projectDir.appendingPathComponent("README.md"), atomically: true, encoding: .utf8)
            let (_, projectBody) = try await Self.requestJSON(
                method: "POST",
                url: server.baseURL.appendingPathComponent("/api/projects"),
                token: server.token,
                body: ["source": ["type": "local", "path": projectDir.path]]
            )
            let projectId = try XCTUnwrap((projectBody["project"] as? [String: Any])?["id"] as? String)
            let (_, started) = try await Self.requestJSON(
                method: "POST",
                url: server.baseURL.appendingPathComponent("/api/sessions"),
                token: server.token,
                body: [
                    "projectId": projectId,
                    "provider": "codex",
                    "purpose": "iOS scroll and status real server verification",
                    "input": ["text": "첫 대화 로드 확인"]
                ]
            )
            let sessionId = try XCTUnwrap(started["sessionId"] as? String)
            try await waitForTurns(baseURL: server.baseURL, token: server.token, sessionId: sessionId, count: 1)

            _ = try await profiles.selectProfile(id: offlineProfile.id)
            let sessionStore = AppStores.makeProjectSessionStore(projectRepo: repository)
            sessionStore.send(.open(sessionId: sessionId, projectName: "scroll-status", cachedSession: nil))
            sessionStore.send(.updateComposer("연결 끊겨도 남는 초안"))
            try await wait("오프라인 실패") { !sessionStore.state.isFetching && sessionStore.state.errorMessage != nil }
            XCTAssertTrue(sessionStore.state.isOffline)
            XCTAssertTrue(sessionStore.state.messages.isEmpty)
            XCTAssertEqual(sessionStore.state.composerText, "연결 끊겨도 남는 초안")

            _ = try await profiles.selectProfile(id: liveProfile.id)
            sessionStore.send(.refresh)
            XCTAssertTrue(sessionStore.state.isFetching)
            XCTAssertNil(sessionStore.state.errorMessage)
            XCTAssertEqual(sessionStore.state.composerText, "연결 끊겨도 남는 초안")
            try await wait("재연결 대화 로드") { !sessionStore.state.isFetching && !sessionStore.state.messages.isEmpty }
            XCTAssertFalse(sessionStore.state.isOffline)
            XCTAssertNil(sessionStore.state.errorMessage)
            XCTAssertEqual(sessionStore.state.composerText, "연결 끊겨도 남는 초안")

            let botA = try await Self.requestJSON(
                method: "POST",
                url: server.baseURL.appendingPathComponent("/api/bots"),
                token: server.token,
                body: ["slug": "scroll-bot-a", "displayName": "scroll-bot-a", "kind": "specialist", "role": "ops"]
            )
            let botAId = try XCTUnwrap((botA.1["bot"] as? [String: Any])?["botId"] as? String)
            let room = try await repository.createRoom(
                name: "이전 대화 실서버 점검",
                mode: "coordinator",
                botIds: [botAId],
                maxHops: 2,
                coordinatorBotId: botAId,
                starterPrompt: nil
            )
            let baseMs = 1_760_000_000_000
            let rows = (1...45).map { seq in
                "('msg-scroll-\(seq)', '\(room.id)', NULL, 'owner', 'owner:mobile', 0, 'inline', '메시지 \(seq)', 'sha-\(seq)', NULL, \(baseMs + seq * 1000), \(seq))"
            }.joined(separator: ",\n")
            try Self.sql(
                server.homeDir.appendingPathComponent("agentflow.db"),
                """
                INSERT INTO p4_room_messages (
                    msg_id, room_id, chain_id, origin_class, author_ref, taint,
                    body_ref, body_text, body_sha256, envelope_xml, created_at, seq_order
                ) VALUES \(rows);
                """
            )

            let reducer = RoomDetailReducer()
            let initialRoom = try await repository.fetchRoomDetail(roomId: room.id)
            let maybeFirstPage = try await repository.fetchRoomMessagesPage(
                roomId: room.id,
                beforeSeq: nil,
                limit: RoomDetailState.defaultMessagePageSize
            )
            let firstPage = try XCTUnwrap(maybeFirstPage)
            XCTAssertEqual(firstPage.messages.count, RoomDetailState.defaultMessagePageSize)
            XCTAssertTrue(firstPage.hasMore)
            XCTAssertNotNil(firstPage.nextBeforeSeq)

            var roomState = reducer.reduce(state: RoomDetailState(roomId: room.id), intent: .loadedPage(room: initialRoom, page: firstPage)).state
            roomState = reducer.reduce(state: roomState, intent: .updateComposer("그룹 방 초안")).state
            XCTAssertEqual(roomState.room?.messages.count, 40)
            XCTAssertTrue(roomState.hasMoreMessages)
            XCTAssertFalse(roomState.olderMessagesLoadFailed)

            let loadOlderResult = reducer.reduce(state: roomState, intent: .loadOlderMessages)
            roomState = loadOlderResult.state
            let olderToken = try XCTUnwrap(roomState.activeLoadOlderRequestToken)
            let beforeSeq = try XCTUnwrap(roomState.nextBeforeSeq)

            _ = try await profiles.selectProfile(id: offlineProfile.id)
            do {
                _ = try await repository.fetchRoomMessagesPage(
                    roomId: room.id,
                    beforeSeq: beforeSeq,
                    limit: RoomDetailState.defaultMessagePageSize
                )
                XCTFail("오프라인 프로필에서 이전 대화 요청이 성공했습니다")
            } catch {
                let message = UserFacingCopy.errorMessageKo(error)
                roomState = reducer.reduce(
                    state: roomState,
                    intent: .olderMessagesLoadFailed(roomId: room.id, message: message, requestToken: olderToken)
                ).state
            }
            XCTAssertTrue(roomState.olderMessagesLoadFailed)
            XCTAssertEqual(roomState.composerText, "그룹 방 초안")

            _ = try await profiles.selectProfile(id: liveProfile.id)
            roomState = reducer.reduce(state: roomState, intent: .refresh).state
            XCTAssertFalse(roomState.olderMessagesLoadFailed)
            let reloadedRoom = try await repository.fetchRoomDetail(roomId: room.id)
            let maybeReloadedPage = try await repository.fetchRoomMessagesPage(
                roomId: room.id,
                beforeSeq: nil,
                limit: RoomDetailState.defaultMessagePageSize
            )
            let reloadedPage = try XCTUnwrap(maybeReloadedPage)
            roomState = reducer.reduce(state: roomState, intent: .loadedPage(room: reloadedRoom, page: reloadedPage)).state
            XCTAssertFalse(roomState.olderMessagesLoadFailed)
            XCTAssertEqual(roomState.composerText, "그룹 방 초안")

            let retryOlder = reducer.reduce(state: roomState, intent: .loadOlderMessages)
            roomState = retryOlder.state
            let retryToken = try XCTUnwrap(roomState.activeLoadOlderRequestToken)
            let retryBeforeSeq = try XCTUnwrap(roomState.nextBeforeSeq)
            let maybeOlderPage = try await repository.fetchRoomMessagesPage(
                roomId: room.id,
                beforeSeq: retryBeforeSeq,
                limit: RoomDetailState.defaultMessagePageSize
            )
            let olderPage = try XCTUnwrap(maybeOlderPage)
            roomState = reducer.reduce(
                state: roomState,
                intent: .olderMessagesLoaded(roomId: room.id, page: olderPage, requestToken: retryToken)
            ).state
            XCTAssertFalse(roomState.olderMessagesLoadFailed)
            XCTAssertFalse(roomState.hasMoreMessages)
            XCTAssertEqual(roomState.room?.messages.count, 45)
            XCTAssertEqual(roomState.composerText, "그룹 방 초안")
        } catch {
            caught = error
        }
        try? await profiles.deleteProfile(id: liveProfile.id)
        try? await profiles.deleteProfile(id: offlineProfile.id)
        await server.stop()
        if let caught { throw caught }
    }
}
#endif
